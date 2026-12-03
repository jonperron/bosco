//! The teams service against a real database (port of `apps/api/test/teams/
//! teams.integration.test.ts`, service side: 400 and 401 come with the routes). Fictitious
//! records on example.test (RFC 2606).

// A failed setup step aborts the test; clippy.toml's in-tests allowances do not reach helpers.
#![allow(clippy::unwrap_used, clippy::panic)]

#[allow(dead_code)]
mod common;

use std::time::{Duration, Instant};

use bosco_contract::people::PeopleService;
use bosco_contract::teams::{TeamsError, TeamsService};
use bosco_contract::validation::{Email, Name};
use bosco_contract::{Managed, ManagerContext, ManagerOf, PersonId, RightsService, TeamId};
use common::fixture::{Actor, Fixture, build_fixture};
use common::with_migrated_pool;
use sqlx::PgPool;
use uuid::Uuid;

struct Setup {
    pool: PgPool,
    rights: RightsService,
    teams: TeamsService,
    fixture: Fixture,
}

impl Setup {
    async fn new(pool: PgPool) -> Self {
        let fixture = build_fixture(&pool).await;
        Self {
            rights: RightsService::new(pool.clone(), false),
            teams: TeamsService::new(pool.clone()),
            pool,
            fixture,
        }
    }

    async fn manager(&self, actor: Actor) -> ManagerContext {
        self.fixture.manager(&self.rights, actor).await.unwrap()
    }

    async fn new_team(&self, actor: Actor, team_name: &str) -> TeamId {
        let manager = self.manager(actor).await;
        TeamId(
            self.teams
                .create(&manager, &name(team_name))
                .await
                .unwrap()
                .id,
        )
    }

    async fn owned(&self, actor: Actor, team: TeamId) -> ManagerOf<TeamId> {
        let manager = self.manager(actor).await;
        self.rights.manager_of(&manager, team).await.unwrap()
    }

    async fn managed(&self, actor: Actor, person: PersonId) -> Managed<PersonId> {
        let manager = self.manager(actor).await;
        self.rights.managed(&manager, person).await.unwrap()
    }

    async fn target(&self) -> Managed<PersonId> {
        self.managed(Actor::Current, self.fixture.target).await
    }

    async fn member_ids(&self, team: TeamId) -> Vec<Uuid> {
        let owned = self.owned(Actor::Current, team).await;
        let detail = self.teams.read(&owned).await.unwrap();
        detail
            .members
            .iter()
            .map(|member| member.person_id)
            .collect()
    }

    async fn hand_over(&self, from: Actor, to_email: &str) {
        let person = self.managed(from, self.fixture.target).await;
        let mut tx = self.pool.begin().await.unwrap();
        PeopleService::hand_over(&mut tx, &person, &Email::parse(to_email).unwrap())
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
}

fn name(raw: &str) -> Name {
    Name::parse(raw).unwrap()
}

#[tokio::test]
async fn creates_a_team_owned_by_the_caller_lists_by_name_and_renames() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let current = setup.manager(Actor::Current).await;
        let beta = setup
            .teams
            .create(&current, &name("  Beta  "))
            .await
            .unwrap();
        assert_eq!(beta.name, "Beta", "trimmed");
        assert_eq!(
            beta.manager_person_id,
            Some(setup.fixture.person(Actor::Current).0),
            "owned by the caller"
        );
        setup.new_team(Actor::Current, "Alpha").await;
        setup.new_team(Actor::Other, "Theirs").await;
        let names: Vec<String> = setup
            .teams
            .list(&current)
            .await
            .unwrap()
            .into_iter()
            .map(|team| team.name)
            .collect();
        assert_eq!(names, ["Alpha", "Beta"], "own teams, by name");

        let owned = setup.owned(Actor::Current, TeamId(beta.id)).await;
        let renamed = setup.teams.rename(&owned, &name("Gamma")).await.unwrap();
        assert_eq!(
            (renamed.id, renamed.name.as_str()),
            (beta.id, "Gamma"),
            "renamed"
        );
    })
    .await;
}

#[tokio::test]
async fn adds_a_person_the_caller_manages_once_and_ends_the_membership() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let team = setup.new_team(Actor::Current, "Platform").await;
        let owned = setup.owned(Actor::Current, team).await;
        let target = setup.target().await;

        let added = setup.teams.add_member(&owned, &target).await.unwrap();
        assert_eq!(
            (added.person_id, added.display_name.as_str()),
            (setup.fixture.target.0, "Target"),
            "member"
        );
        let twice = setup.teams.add_member(&owned, &target).await;
        assert!(matches!(twice, Err(TeamsError::AlreadyMember)), "{twice:?}");
        assert_eq!(
            setup.member_ids(team).await,
            [setup.fixture.target.0],
            "listed"
        );

        setup.teams.end_membership(&owned, &target).await.unwrap();
        let again = setup.teams.end_membership(&owned, &target).await;
        assert!(matches!(again, Err(TeamsError::NotMember)), "{again:?}");
        assert!(setup.member_ids(team).await.is_empty(), "ended");
        assert!(
            setup.teams.add_member(&owned, &target).await.is_ok(),
            "added back"
        );
    })
    .await;
}

#[tokio::test]
async fn refuses_proofs_of_two_different_managers() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let theirs = setup.new_team(Actor::NPlus2, "Theirs").await;
        let owned = setup.owned(Actor::NPlus2, theirs).await;
        // nPlus2 does not manage the target: current does.
        let target = setup.target().await;
        let added = setup.teams.add_member(&owned, &target).await;
        assert!(
            matches!(added, Err(TeamsError::NotManaged)),
            "add: {added:?}"
        );
        let ended = setup.teams.end_membership(&owned, &target).await;
        assert!(
            matches!(ended, Err(TeamsError::NotMember)),
            "end: {ended:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn a_proof_made_before_a_handover_adds_nobody_after_it() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let team = setup.new_team(Actor::Current, "Platform").await;
        let owned = setup.owned(Actor::Current, team).await;
        let stale = setup.target().await;
        setup.hand_over(Actor::Current, "other@example.test").await;
        let added = setup.teams.add_member(&owned, &stale).await;
        assert!(matches!(added, Err(TeamsError::NotManaged)), "{added:?}");
    })
    .await;
}

#[tokio::test]
async fn hides_and_keeps_the_membership_of_a_handed_over_member() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let team = setup.new_team(Actor::Current, "Platform").await;
        let owned = setup.owned(Actor::Current, team).await;
        let stale = setup.target().await;
        setup.teams.add_member(&owned, &stale).await.unwrap();

        setup
            .hand_over(Actor::Current, "previous@example.test")
            .await;
        assert!(setup.member_ids(team).await.is_empty(), "hidden");
        let ended = setup.teams.end_membership(&owned, &stale).await;
        assert!(matches!(ended, Err(TeamsError::NotMember)), "{ended:?}");
        let open: Vec<bool> = sqlx::query_scalar(
            "select ended_at is null from core.team_membership where team_id = $1",
        )
        .bind(team.0)
        .fetch_all(&setup.pool)
        .await
        .unwrap();
        assert_eq!(open, [false], "the row stays, ended by the handover");

        setup
            .hand_over(Actor::Previous, "current@example.test")
            .await;
        assert!(
            setup.member_ids(team).await.is_empty(),
            "not back on return"
        );
    })
    .await;
}

#[tokio::test]
async fn does_not_wait_for_the_people_writes_lock() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let team = setup.new_team(Actor::Current, "Platform").await;
        let owned = setup.owned(Actor::Current, team).await;
        let target = setup.target().await;
        let current = setup.manager(Actor::Current).await;
        let mut holder = setup.pool.begin().await.unwrap();
        sqlx::query("select pg_advisory_xact_lock(hashtext('bosco.people_import'))")
            .execute(&mut *holder)
            .await
            .unwrap();
        let started = Instant::now();
        let created = setup.teams.create(&current, &name("Other")).await;
        let added = setup.teams.add_member(&owned, &target).await;
        let elapsed = started.elapsed();
        holder.rollback().await.unwrap();
        assert!(created.is_ok() && added.is_ok(), "{created:?} {added:?}");
        assert!(elapsed < Duration::from_secs(4), "took {elapsed:?}");
    })
    .await;
}

#[tokio::test]
async fn answers_busy_while_a_handover_holds_the_person_s_attachment() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let team = setup.new_team(Actor::Current, "Platform").await;
        let owned = setup.owned(Actor::Current, team).await;
        let target = setup.target().await;
        let mut holder = setup.pool.begin().await.unwrap();
        sqlx::query("update core.manager_attachment set updated_at = now() where person_id = $1")
            .bind(setup.fixture.target.0)
            .execute(&mut *holder)
            .await
            .unwrap();
        let added = setup.teams.add_member(&owned, &target).await;
        holder.rollback().await.unwrap();
        assert!(matches!(added, Err(TeamsError::Busy)), "{added:?}");
    })
    .await;
}
