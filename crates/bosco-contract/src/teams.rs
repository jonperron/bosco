//! The teams of the signed-in manager (port of `apps/api/src/teams/teams.service.ts`): only
//! those they own. Every operation on one team takes the [`ManagerOf`] proof, and a membership
//! change also the [`Managed`] proof of the person.

use bosco_db::DriverError;
use bosco_db::teams::{self, Membership, TeamError, TeamMemberRefusal};
pub use bosco_db::teams::{Team, TeamMember};
use sqlx::PgPool;

use crate::proofs::{Managed, ManagerContext, ManagerOf, PersonId, TeamId};
use crate::validation::Name;

/// Why a team operation was refused. Each variant is one Nest answer (status, code, message);
/// the table is in `openwiki/architecture/rust-contract-people.md`.
#[derive(Debug, thiserror::Error)]
pub enum TeamsError {
    /// 404: not a team the manager owns.
    #[error("No such team among your teams.")]
    NoTeam,
    /// 404: the manager does not manage this person now.
    #[error("No such person among the people you manage.")]
    NotManaged,
    /// 404: not a current member, or a member the manager no longer manages.
    #[error("No such current member in this team among the people you manage.")]
    NotMember,
    /// 409: the person is already a member.
    #[error("This person is already a member of this team.")]
    AlreadyMember,
    /// 503, code `people_writes_busy`, `Retry-After`: a handover or import held the person's
    /// attachment past the bound.
    #[error("Another people write is in progress; try again shortly.")]
    Busy,
    /// 500: the database failed.
    #[error("database query failed: {0}")]
    Database(#[source] DriverError),
}

impl From<TeamError> for TeamsError {
    fn from(error: TeamError) -> Self {
        match error {
            TeamError::MemberRefused(TeamMemberRefusal::TeamNotOwned) => Self::NoTeam,
            TeamError::MemberRefused(TeamMemberRefusal::PersonNotManaged) => Self::NotManaged,
            TeamError::MemberRefused(TeamMemberRefusal::AlreadyMember) => Self::AlreadyMember,
            TeamError::Busy => Self::Busy,
            TeamError::Query(error) => Self::Database(error),
        }
    }
}

/// A team and its current members the manager manages now (someone handed over is hidden).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamDetail {
    pub team: Team,
    pub members: Vec<TeamMember>,
}

/// The team operations of the team routes.
#[derive(Debug, Clone)]
pub struct TeamsService {
    pool: PgPool,
}

impl TeamsService {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// The teams the manager owns, by name.
    pub async fn list(&self, manager: &ManagerContext) -> Result<Vec<Team>, TeamsError> {
        Ok(teams::list_owned_teams(&self.pool, manager.person_id().0).await?)
    }

    /// A new team owned by the manager.
    pub async fn create(&self, manager: &ManagerContext, name: &Name) -> Result<Team, TeamsError> {
        Ok(teams::create_owned_team(&self.pool, manager.person_id().0, name.as_str()).await?)
    }

    /// The team and its visible members.
    pub async fn read(&self, team: &ManagerOf<TeamId>) -> Result<TeamDetail, TeamsError> {
        let (manager, team_id) = (team.manager().0, team.subject().0);
        let found = teams::find_owned_team(&self.pool, manager, team_id)
            .await?
            .ok_or(TeamsError::NoTeam)?;
        let members = teams::list_visible_members(&self.pool, manager, team_id).await?;
        Ok(TeamDetail {
            team: found,
            members,
        })
    }

    pub async fn rename(&self, team: &ManagerOf<TeamId>, name: &Name) -> Result<Team, TeamsError> {
        teams::rename_owned_team(
            &self.pool,
            team.manager().0,
            team.subject().0,
            name.as_str(),
        )
        .await?
        .ok_or(TeamsError::NoTeam)
    }

    /// Makes the person a member from now. Both proofs must be the same manager's.
    pub async fn add_member(
        &self,
        team: &ManagerOf<TeamId>,
        person: &Managed<PersonId>,
    ) -> Result<TeamMember, TeamsError> {
        if team.manager() != person.manager() {
            return Err(TeamsError::NotManaged);
        }
        Ok(teams::add_team_member(&self.pool, membership(team, person)).await?)
    }

    /// Ends the person's open membership; the row stays, as history. Both proofs must be the
    /// same manager's.
    pub async fn end_membership(
        &self,
        team: &ManagerOf<TeamId>,
        person: &Managed<PersonId>,
    ) -> Result<(), TeamsError> {
        if team.manager() != person.manager() {
            return Err(TeamsError::NotMember);
        }
        if teams::end_team_membership(&self.pool, membership(team, person)).await? {
            Ok(())
        } else {
            Err(TeamsError::NotMember)
        }
    }
}

fn membership(team: &ManagerOf<TeamId>, person: &Managed<PersonId>) -> Membership {
    Membership {
        manager_id: team.manager().0,
        team_id: team.subject().0,
        person_id: person.subject().0,
    }
}
