//! The rights service (port of `apps/api/src/rights/`): the only way to a
//! [`ManagerContext`] or a proof. Every decision reads the attachments through `bosco-db`.

use bosco_db::access::{self, AccessError};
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
}

/// An archived 1:1 note (written before the person changed manager), as stored. Both ids come
/// from the stored note, never from the request; the reader is the [`ManagerContext`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchivedOneOnOne {
    /// The manager who wrote the note.
    pub author: PersonId,
    /// The person the note is about.
    pub person: PersonId,
}

/// Decides the rights for the features and modules to ask.
#[derive(Debug, Clone)]
pub struct RightsService {
    pool: PgPool,
    one_on_one_sharing: bool,
}

impl RightsService {
    /// `one_on_one_sharing` is the install's `ONE_ON_ONE_SHARING` setting.
    pub fn new(pool: PgPool, one_on_one_sharing: bool) -> Self {
        Self {
            pool,
            one_on_one_sharing,
        }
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
