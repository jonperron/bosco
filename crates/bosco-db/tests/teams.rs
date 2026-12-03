//! Teams and memberships, case for case with `packages/db/test/teams.integration.test.ts`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::future::Future;
use std::time::Duration;

use bosco_db::access::{Handover, create_managed_person, hand_over_person};
use bosco_db::accounts::{OidcIdentity, upsert_account_from_oidc};
use bosco_db::teams::{
    Membership, TeamError, TeamMemberRefusal, add_team_member, create_owned_team,
    end_team_membership, find_owned_team, list_member_teams, list_owned_teams,
    list_visible_members, rename_owned_team,
};
use common::with_migrated_pool;
use sqlx::{Connection, PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

// Fictitious records on the reserved example.com domain (RFC 2606).
async fn manager(pool: &PgPool, name: &str) -> Uuid {
    let identity = OidcIdentity {
        subject: format!("sub-{name}"),
        email: format!("{name}@example.com"),
        display_name: name.to_owned(),
    };
    upsert_account_from_oidc(pool, &identity)
        .await
        .unwrap()
        .person_id
        .expect("sign-in linked no person")
}

struct Fixture {
    pool: PgPool,
    url: String,
    owner: Uuid,
    other: Uuid,
    report: Uuid,
}

/// The TypeScript suite's `beforeEach`: two signed-in managers, the owner managing Report.
async fn with_fixture<F, Fut>(body: F)
where
    F: FnOnce(Fixture) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    with_migrated_pool(|pool, url| async move {
        let owner = manager(&pool, "owner").await;
        let other = manager(&pool, "other").await;
        let report = create_managed_person(&pool, owner, "Report", "report@example.com")
            .await
            .unwrap()
            .id;
        body(Fixture {
            pool,
            url,
            owner,
            other,
            report,
        })
        .await;
    })
    .await;
}

/// "added", or the refusal; any other error fails the test.
fn refusal(outcome: Result<impl std::fmt::Debug, TeamError>) -> Option<TeamMemberRefusal> {
    match outcome {
        Ok(_) => None,
        Err(TeamError::MemberRefused(reason)) => Some(reason),
        Err(error) => panic!("unexpected error: {error:?}"),
    }
}

async fn visible_ids(pool: &PgPool, manager_id: Uuid, team_id: Uuid) -> Vec<Uuid> {
    list_visible_members(pool, manager_id, team_id)
        .await
        .unwrap()
        .into_iter()
        .map(|member| member.person_id)
        .collect()
}

async fn hand_over(pool: &PgPool, person_id: Uuid, from: Uuid, to_email: &str) {
    let mut tx = pool.begin().await.unwrap();
    let handover = Handover {
        person_id,
        from_manager_id: from,
        to_manager_email: to_email.to_owned(),
    };
    hand_over_person(&mut tx, &handover).await.unwrap();
    tx.commit().await.unwrap();
}

/// Begins a transaction on a separate connection that updates the person's attachment rows,
/// as a handover or import does, and keeps their row locks until it ends.
async fn hold_attachment(url: &str, person_id: Uuid) -> PgConnection {
    let mut holder = PgConnection::connect(url).await.unwrap();
    sqlx::query("begin").execute(&mut holder).await.unwrap();
    sqlx::query("update core.manager_attachment set updated_at = now() where person_id = $1")
        .bind(person_id)
        .execute(&mut holder)
        .await
        .unwrap();
    holder
}

async fn roll_back(mut holder: PgConnection) {
    sqlx::query("rollback").execute(&mut holder).await.unwrap();
    holder.close().await.unwrap();
}

#[tokio::test]
async fn lists_finds_and_renames_only_the_teams_the_manager_owns() {
    with_fixture(|f| async move {
        let beta = create_owned_team(&f.pool, f.owner, "Beta").await.unwrap();
        create_owned_team(&f.pool, f.owner, "Alpha").await.unwrap();
        create_owned_team(&f.pool, f.other, "Other").await.unwrap();
        let names: Vec<String> = list_owned_teams(&f.pool, f.owner)
            .await
            .unwrap()
            .into_iter()
            .map(|team| team.name)
            .collect();
        assert_eq!(names, ["Alpha", "Beta"]);
        assert_eq!(
            find_owned_team(&f.pool, f.other, beta.id).await.unwrap(),
            None
        );
        let stolen = rename_owned_team(&f.pool, f.other, beta.id, "Stolen").await;
        assert_eq!(stolen.unwrap(), None);
        let renamed = rename_owned_team(&f.pool, f.owner, beta.id, "Gamma").await;
        assert_eq!(
            renamed.unwrap().map(|team| team.name).as_deref(),
            Some("Gamma")
        );
        let found = find_owned_team(&f.pool, f.owner, beta.id).await.unwrap();
        assert_eq!(found.map(|team| team.name).as_deref(), Some("Gamma"));
    })
    .await;
}

#[tokio::test]
async fn adds_a_person_the_owner_manages_now_once_and_ends_the_membership_as_history() {
    with_fixture(|f| async move {
        let team = create_owned_team(&f.pool, f.owner, "Team").await.unwrap();
        let input = Membership {
            manager_id: f.owner,
            team_id: team.id,
            person_id: f.report,
        };
        let added = add_team_member(&f.pool, input).await.unwrap();
        assert_eq!(
            (added.person_id, added.display_name.as_str()),
            (f.report, "Report")
        );
        assert_eq!(
            refusal(add_team_member(&f.pool, input).await),
            Some(TeamMemberRefusal::AlreadyMember)
        );
        assert_eq!(visible_ids(&f.pool, f.owner, team.id).await, [f.report]);
        // Rust-only: the member's page lists the team while the owner manages them.
        let member_of = list_member_teams(&f.pool, f.owner, f.report).await.unwrap();
        assert_eq!(
            member_of.iter().map(|t| t.id).collect::<Vec<_>>(),
            [team.id]
        );
        assert!(end_team_membership(&f.pool, input).await.unwrap());
        assert!(!end_team_membership(&f.pool, input).await.unwrap());
        assert_eq!(
            visible_ids(&f.pool, f.owner, team.id).await,
            Vec::<Uuid>::new()
        );
        assert_eq!(
            list_member_teams(&f.pool, f.owner, f.report)
                .await
                .unwrap()
                .len(),
            0
        );
        assert_eq!(refusal(add_team_member(&f.pool, input).await), None);
        let rows: i64 = sqlx::query_scalar(
            "select count(*) from core.team_membership where team_id = $1 and person_id = $2",
        )
        .bind(team.id)
        .bind(f.report)
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!(rows, 2);
    })
    .await;
}

#[tokio::test]
async fn refuses_a_team_the_manager_does_not_own_and_a_person_they_do_not_manage_now() {
    with_fixture(|f| async move {
        let mine = create_owned_team(&f.pool, f.owner, "Mine").await.unwrap();
        let theirs = create_owned_team(&f.pool, f.other, "Theirs").await.unwrap();
        let membership = |team_id, person_id| Membership {
            manager_id: f.owner,
            team_id,
            person_id,
        };
        assert_eq!(
            refusal(add_team_member(&f.pool, membership(theirs.id, f.report)).await),
            Some(TeamMemberRefusal::TeamNotOwned)
        );
        assert_eq!(
            refusal(add_team_member(&f.pool, membership(mine.id, f.other)).await),
            Some(TeamMemberRefusal::PersonNotManaged)
        );
        add_team_member(&f.pool, membership(mine.id, f.report))
            .await
            .unwrap();
        let by_other = Membership {
            manager_id: f.other,
            ..membership(mine.id, f.report)
        };
        assert!(!end_team_membership(&f.pool, by_other).await.unwrap());
        // Rust-only: another manager does not see the team on the member's page.
        assert_eq!(
            list_member_teams(&f.pool, f.other, f.report)
                .await
                .unwrap()
                .len(),
            0
        );
    })
    .await;
}

#[tokio::test]
async fn ends_a_handed_over_persons_memberships_in_the_old_owners_teams_only_those() {
    with_fixture(|f| async move {
        let team = create_owned_team(&f.pool, f.owner, "Team").await.unwrap();
        let input = Membership {
            manager_id: f.owner,
            team_id: team.id,
            person_id: f.report,
        };
        add_team_member(&f.pool, input).await.unwrap();
        let theirs = create_owned_team(&f.pool, f.other, "Theirs").await.unwrap();
        sqlx::query(
            "insert into core.team_membership (team_id, person_id, started_at)
             values ($1, $2, '2025-01-01T00:00:00Z')",
        )
        .bind(theirs.id)
        .bind(f.report)
        .execute(&f.pool)
        .await
        .unwrap();
        hand_over(&f.pool, f.report, f.owner, "other@example.com").await;
        let ended: Option<OffsetDateTime> = sqlx::query_scalar(
            "select ended_at from core.manager_attachment where person_id = $1 and manager_id = $2",
        )
        .bind(f.report)
        .bind(f.owner)
        .fetch_one(&f.pool)
        .await
        .unwrap();
        let kept: Vec<Option<OffsetDateTime>> =
            sqlx::query_scalar("select ended_at from core.team_membership where team_id = $1")
                .bind(team.id)
                .fetch_all(&f.pool)
                .await
                .unwrap();
        assert_eq!(kept, [ended]);
        assert!(ended.is_some());
        assert_eq!(visible_ids(&f.pool, f.other, theirs.id).await, [f.report]);
        hand_over(&f.pool, f.report, f.other, "owner@example.com").await;
        assert_eq!(
            visible_ids(&f.pool, f.owner, team.id).await,
            Vec::<Uuid>::new()
        );
        add_team_member(&f.pool, input).await.unwrap();
        assert_eq!(visible_ids(&f.pool, f.owner, team.id).await, [f.report]);
    })
    .await;
}

#[tokio::test]
async fn re_adds_a_member_whose_membership_ended_while_the_add_waited() {
    with_fixture(|f| async move {
        let team = create_owned_team(&f.pool, f.owner, "Team").await.unwrap();
        let input = Membership {
            manager_id: f.owner,
            team_id: team.id,
            person_id: f.report,
        };
        add_team_member(&f.pool, input).await.unwrap();
        let holder = hold_attachment(&f.url, f.report).await;
        let waiting = tokio::spawn({
            let pool = f.pool.clone();
            async move { refusal(add_team_member(&pool, input).await) }
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        let ended = end_team_membership(&f.pool, input).await.unwrap();
        roll_back(holder).await;
        assert!(ended);
        assert_eq!(waiting.await.unwrap(), None);
    })
    .await;
}

#[tokio::test]
async fn answers_busy_when_an_attachment_writer_holds_the_attachment_past_the_bound() {
    with_fixture(|f| async move {
        let team = create_owned_team(&f.pool, f.owner, "Team").await.unwrap();
        let holder = hold_attachment(&f.url, f.report).await;
        let outcome = add_team_member(
            &f.pool,
            Membership {
                manager_id: f.owner,
                team_id: team.id,
                person_id: f.report,
            },
        )
        .await;
        roll_back(holder).await;
        assert!(matches!(outcome, Err(TeamError::Busy)), "{outcome:?}");
    })
    .await;
}
