//! The teams of lot 5 (port of `packages/db/src/teams.ts`). A team belongs to the manager
//! named by `team.manager_person_id`: only they see and edit it. Its members are open
//! memberships; the owner sees a member only while they manage that person now. A handover
//! ends the person's memberships in the previous manager's teams (`hand_over_person`).

use sqlx::{PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::DriverError;
use crate::migrate::LOCK_NOT_AVAILABLE;

/// A row of `core.team`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Team {
    pub id: Uuid,
    pub name: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
    pub manager_person_id: Option<Uuid>,
}

/// A team as a member's page lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamSummary {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamMember {
    pub person_id: Uuid,
    pub display_name: String,
    pub started_at: OffsetDateTime,
}

/// The manager, team and person a membership change names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Membership {
    pub manager_id: Uuid,
    pub team_id: Uuid,
    pub person_id: Uuid,
}

/// Why a member could not be added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamMemberRefusal {
    TeamNotOwned,
    PersonNotManaged,
    AlreadyMember,
}

/// What can go wrong with teams.
#[derive(Debug, thiserror::Error)]
pub enum TeamError {
    #[error("team member refused: {0:?}")]
    MemberRefused(TeamMemberRefusal),
    /// An attachment writer (handover, import) held the person's attachment past the bound:
    /// retry later (HTTP 503, code `people_writes_busy`).
    #[error("another people write is in progress; try again shortly")]
    Busy,
    #[error("database query failed: {0}")]
    Query(DriverError),
}

impl From<sqlx::Error> for TeamError {
    fn from(error: sqlx::Error) -> Self {
        Self::Query(error.into())
    }
}

/// The teams the manager owns, by name.
pub async fn list_owned_teams(
    executor: impl PgExecutor<'_>,
    manager_id: Uuid,
) -> Result<Vec<Team>, TeamError> {
    Ok(sqlx::query_as!(
        Team,
        "select id, name, created_at, updated_at, manager_person_id from core.team
         where manager_person_id = $1 order by name, id",
        manager_id,
    )
    .fetch_all(executor)
    .await?)
}

/// The team, if the manager owns it; `None` otherwise, whether or not it exists.
pub async fn find_owned_team(
    executor: impl PgExecutor<'_>,
    manager_id: Uuid,
    team_id: Uuid,
) -> Result<Option<Team>, TeamError> {
    Ok(sqlx::query_as!(
        Team,
        "select id, name, created_at, updated_at, manager_person_id from core.team
         where id = $1 and manager_person_id = $2",
        team_id,
        manager_id,
    )
    .fetch_optional(executor)
    .await?)
}

pub async fn create_owned_team(
    executor: impl PgExecutor<'_>,
    manager_id: Uuid,
    name: &str,
) -> Result<Team, TeamError> {
    Ok(sqlx::query_as!(
        Team,
        "insert into core.team (name, manager_person_id) values ($1, $2)
         returning id, name, created_at, updated_at, manager_person_id",
        name,
        manager_id,
    )
    .fetch_one(executor)
    .await?)
}

/// Renames the team if the manager owns it; `None` otherwise.
pub async fn rename_owned_team(
    executor: impl PgExecutor<'_>,
    manager_id: Uuid,
    team_id: Uuid,
    name: &str,
) -> Result<Option<Team>, TeamError> {
    Ok(sqlx::query_as!(
        Team,
        "update core.team set name = $3, updated_at = now() where id = $1 and manager_person_id = $2
         returning id, name, created_at, updated_at, manager_person_id",
        team_id,
        manager_id,
        name,
    )
    .fetch_optional(executor)
    .await?)
}

/// The manager's teams the person is an open member of, by name, while the manager manages
/// them.
pub async fn list_member_teams(
    executor: impl PgExecutor<'_>,
    manager_id: Uuid,
    person_id: Uuid,
) -> Result<Vec<TeamSummary>, TeamError> {
    Ok(sqlx::query_as!(
        TeamSummary,
        "select t.id, t.name from core.team_membership tm join core.team t on t.id = tm.team_id
         where tm.person_id = $2 and tm.ended_at is null and t.manager_person_id = $1
           and exists (select 1 from core.manager_attachment m where m.person_id = tm.person_id
                       and m.manager_id = $1 and m.ended_at is null)
         order by t.name, t.id",
        manager_id,
        person_id,
    )
    .fetch_all(executor)
    .await?)
}

/// The open members of the team whom the manager manages now, by name. The caller checks that
/// the manager owns the team.
pub async fn list_visible_members(
    executor: impl PgExecutor<'_>,
    manager_id: Uuid,
    team_id: Uuid,
) -> Result<Vec<TeamMember>, TeamError> {
    Ok(sqlx::query_as!(
        TeamMember,
        "select tm.person_id, p.display_name, tm.started_at
         from core.team_membership tm join core.person p on p.id = tm.person_id
         where tm.team_id = $2 and tm.ended_at is null
           and exists (select 1 from core.manager_attachment m where m.person_id = tm.person_id
                       and m.manager_id = $1 and m.ended_at is null)
         order by p.display_name, p.id",
        manager_id,
        team_id,
    )
    .fetch_all(executor)
    .await?)
}

/// Adds a person the manager manages now to a team they own. No people-writes lock: this
/// writes neither a person nor an attachment. A share lock on the person's open attachment
/// keeps the "manages now" check true until commit instead: a handover or import must update
/// that row to end it, so it waits for this transaction (and this one waits, bounded, 5 s, for
/// theirs).
pub async fn add_team_member(
    pool: &PgPool,
    membership: Membership,
) -> Result<TeamMember, TeamError> {
    match add_once(pool, membership).await {
        Err(TeamError::Query(error)) => Err(
            if error.constraint() == Some("team_membership_no_overlap") {
                TeamError::MemberRefused(TeamMemberRefusal::AlreadyMember)
            } else if error.code().as_deref() == Some(LOCK_NOT_AVAILABLE) {
                TeamError::Busy
            } else {
                TeamError::Query(error)
            },
        ),
        outcome => outcome,
    }
}

async fn add_once(pool: &PgPool, membership: Membership) -> Result<TeamMember, TeamError> {
    let Membership {
        manager_id,
        team_id,
        person_id,
    } = membership;
    let mut tx = pool.begin().await?;
    if find_owned_team(&mut *tx, manager_id, team_id)
        .await?
        .is_none()
    {
        return Err(TeamError::MemberRefused(TeamMemberRefusal::TeamNotOwned));
    }
    sqlx::query!("set local lock_timeout = '5s'")
        .execute(&mut *tx)
        .await?;
    let attachment = sqlx::query_scalar!(
        "select id from core.manager_attachment
         where person_id = $1 and manager_id = $2 and ended_at is null for share",
        person_id,
        manager_id,
    )
    .fetch_optional(&mut *tx)
    .await?;
    if attachment.is_none() {
        return Err(TeamError::MemberRefused(
            TeamMemberRefusal::PersonNotManaged,
        ));
    }
    // The clock after the wait, not the transaction start: an end committed meanwhile is
    // earlier.
    let member = sqlx::query_as!(
        TeamMember,
        r#"with added as (
             insert into core.team_membership (team_id, person_id, started_at)
             values ($1, $2, clock_timestamp()) returning person_id, started_at
           )
           select added.person_id, p.display_name, added.started_at
           from added join core.person p on p.id = added.person_id"#,
        team_id,
        person_id,
    )
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(member)
}

/// Ends the person's open membership of a team the manager owns, if the manager manages the
/// person now (a hidden member cannot be ended either). The row stays, as history. Returns
/// whether a membership ended.
pub async fn end_team_membership(
    executor: impl PgExecutor<'_>,
    membership: Membership,
) -> Result<bool, TeamError> {
    let Membership {
        manager_id,
        team_id,
        person_id,
    } = membership;
    let ended = sqlx::query_scalar!(
        "update core.team_membership tm set ended_at = clock_timestamp(), updated_at = now()
         where tm.team_id = $2 and tm.person_id = $3 and tm.ended_at is null
           and exists (select 1 from core.team t where t.id = $2 and t.manager_person_id = $1)
           and exists (select 1 from core.manager_attachment m where m.person_id = tm.person_id
                       and m.manager_id = $1 and m.ended_at is null)
         returning tm.id",
        manager_id,
        team_id,
        person_id,
    )
    .fetch_all(executor)
    .await?;
    Ok(!ended.is_empty())
}
