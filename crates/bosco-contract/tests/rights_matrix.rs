//! The rights matrix (port of `apps/api/test/rights/rights-matrix.integration.test.ts`), at
//! the service level: no routes yet (R4 step 3), so each row asks `RightsService` the decision
//! its Nest route takes, and names the status that route answers for it. One row per actor x
//! route; every failing row is named in the report, not only the first one.
//!
//! Decision -> Nest status: `Allowed` is the route's success, `NotFound` its refusal (404, or
//! 422 for the import, which refuses the whole file, or "not listed"), `Unlinked` a 403,
//! `NoSession` a 401. The "list" rows read the manager's own scope through bosco-db and the
//! "create" rows need only a manager: there, only the unlinked rows test a rights decision.
// The helpers below are test code too; clippy.toml's in-tests allowance only covers `#[test]`s.
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use bosco_contract::{
    ArchivedOneOnOne, ManagerContext, PersonId, RightsError, RightsService, TeamId,
};
use bosco_db::access::{self, Handover};
use bosco_db::accounts::{self, OidcIdentity};
use bosco_db::sessions;
use bosco_db::teams::{self, Membership};
use sqlx::PgPool;
use uuid::Uuid;

use common::with_migrated_pool;

/// Who acts, seen from the target person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Actor {
    Current,
    Previous,
    Other,
    NPlus2,
    Unlinked,
}

impl Actor {
    fn name(self) -> &'static str {
        match self {
            Actor::Current => "current",
            Actor::Previous => "previous",
            Actor::Other => "other",
            Actor::NPlus2 => "nPlus2",
            Actor::Unlinked => "unlinked",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Decision {
    Allowed,
    NotFound,
    Unlinked,
    NoSession,
}
use Decision::{Allowed, NotFound, Unlinked};

fn decide<T>(result: Result<T, RightsError>) -> Decision {
    match result {
        Ok(_) => Allowed,
        Err(RightsError::NotFound) => NotFound,
        Err(RightsError::Unlinked) => Unlinked,
        Err(RightsError::NoSession) => Decision::NoSession,
        Err(error) => panic!("unexpected rights error: {error}"),
    }
}

/// An actor's session token and person (`None` for the unlinked account).
struct SignedIn {
    account: Uuid,
    token: String,
    person: Option<Uuid>,
}

/// previous hands the target over to current; nPlus2 manages current; other manages no one;
/// unlinked is an account with no person. Fictitious records on example.test (RFC 2606).
struct Fixture {
    target: PersonId,
    current: SignedIn,
    previous: SignedIn,
    other: SignedIn,
    n_plus_2: SignedIn,
    unlinked: SignedIn,
}

impl Fixture {
    fn signed_in(&self, actor: Actor) -> &SignedIn {
        match actor {
            Actor::Current => &self.current,
            Actor::Previous => &self.previous,
            Actor::Other => &self.other,
            Actor::NPlus2 => &self.n_plus_2,
            Actor::Unlinked => &self.unlinked,
        }
    }

    fn person(&self, actor: Actor) -> PersonId {
        PersonId(self.signed_in(actor).person.unwrap())
    }

    async fn manager(
        &self,
        rights: &RightsService,
        actor: Actor,
    ) -> Result<ManagerContext, RightsError> {
        rights
            .manager_for_session(&self.signed_in(actor).token)
            .await
    }
}

/// Signs `name` in: the account (linked to a person at sign-in) and a session.
async fn sign_in(pool: &PgPool, name: &str) -> (Uuid, SignedIn) {
    let identity = OidcIdentity {
        subject: format!("sub-{name}"),
        email: format!("{name}@example.test"),
        display_name: name.to_owned(),
    };
    let account = accounts::upsert_account_from_oidc(pool, &identity)
        .await
        .unwrap();
    let session = sessions::create_session(pool, account.id, 3600)
        .await
        .unwrap();
    let signed_in = SignedIn {
        account: account.id,
        token: session.token,
        person: account.person_id,
    };
    (account.id, signed_in)
}

async fn build_fixture(pool: &PgPool) -> Fixture {
    let (_, previous) = sign_in(pool, "previous").await;
    let (_, current) = sign_in(pool, "current").await;
    let (_, other) = sign_in(pool, "other").await;
    let (_, n_plus_2) = sign_in(pool, "nplus2").await;
    sqlx::query("insert into core.manager_attachment (person_id, manager_id) values ($1, $2)")
        .bind(current.person.unwrap())
        .bind(n_plus_2.person.unwrap())
        .execute(pool)
        .await
        .unwrap();
    let target = access::create_managed_person(
        pool,
        previous.person.unwrap(),
        "Target",
        "target@example.test",
    )
    .await
    .unwrap();
    hand_over(
        pool,
        target.id,
        previous.person.unwrap(),
        "current@example.test",
    )
    .await;
    // An account created before the link existed: no person.
    let (unlinked_id, unlinked) = sign_in(pool, "unlinked").await;
    sqlx::query("update core.account set person_id = null where id = $1")
        .bind(unlinked_id)
        .execute(pool)
        .await
        .unwrap();
    Fixture {
        target: PersonId(target.id),
        current,
        previous,
        other,
        n_plus_2,
        unlinked: SignedIn {
            person: None,
            ..unlinked
        },
    }
}

async fn hand_over(pool: &PgPool, person: Uuid, from: Uuid, to_email: &str) {
    let mut tx = pool.begin().await.unwrap();
    access::hand_over_person(
        &mut tx,
        &Handover {
            person_id: person,
            from_manager_id: from,
            to_manager_email: to_email.to_owned(),
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

/// Asserts every row and names each failing one.
fn assert_rows(table: &str, failures: Vec<String>) {
    assert!(
        failures.is_empty(),
        "{table}: {} row(s) flipped:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

// ---------------------------------------------------------------------------------------------
// Person routes

#[derive(Debug, Clone, Copy)]
enum Route {
    List,
    Read,
    Update,
    HandOver,
    Create,
    Import,
}

const ROUTES: [Route; 6] = [
    Route::List,
    Route::Read,
    Route::Update,
    Route::HandOver,
    Route::Create,
    Route::Import,
];

impl Route {
    fn name(self) -> &'static str {
        match self {
            Route::List => "list",
            Route::Read => "read",
            Route::Update => "update",
            Route::HandOver => "hand over",
            Route::Create => "create",
            Route::Import => "import",
        }
    }

    fn nest_outcome(self, decision: Decision) -> &'static str {
        match (self, decision) {
            (_, Decision::NoSession) => "401",
            (_, Unlinked) => "403",
            (Route::List, Allowed) => "listed",
            (Route::List, NotFound) => "not listed",
            (Route::Read | Route::Update | Route::Import, Allowed) => "200",
            (Route::HandOver, Allowed) => "204",
            (Route::Create, Allowed) => "201",
            (Route::Import, NotFound) => "422",
            (_, NotFound) => "404",
        }
    }
}

const NOT_MANAGER: [Decision; 6] = [NotFound, NotFound, NotFound, NotFound, Allowed, NotFound];

/// Route order: list, read, update, hand over, create, import (as in Nest's MATRIX).
const PERSON_MATRIX: [(Actor, [Decision; 6]); 5] = [
    (Actor::Current, [Allowed; 6]),
    (Actor::Previous, NOT_MANAGER),
    (Actor::Other, NOT_MANAGER),
    (Actor::NPlus2, NOT_MANAGER),
    (Actor::Unlinked, [Unlinked; 6]),
];

async fn person_decision(
    rights: &RightsService,
    pool: &PgPool,
    fixture: &Fixture,
    actor: Actor,
    route: Route,
) -> Decision {
    let manager = match fixture.manager(rights, actor).await {
        Ok(manager) => manager,
        Err(error) => return decide::<()>(Err(error)),
    };
    let manager_id = manager.person_id().0;
    match route {
        Route::List => {
            let listed = access::list_managed_persons(pool, manager_id)
                .await
                .unwrap();
            if listed.iter().any(|person| person.id == fixture.target.0) {
                Allowed
            } else {
                NotFound
            }
        }
        // The import refuses a file naming a person the manager does not manage now.
        Route::Read | Route::Update | Route::HandOver | Route::Import => {
            decide(rights.managed(&manager, fixture.target).await)
        }
        Route::Create => {
            // The new person is attached to whoever created it.
            let email = format!("new-{}@example.test", actor.name());
            let created = access::create_managed_person(pool, manager_id, "New", &email)
                .await
                .unwrap();
            decide(rights.managed(&manager, PersonId(created.id)).await)
        }
    }
}

#[tokio::test]
async fn rights_matrix_person_routes() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let rights = RightsService::new(pool.clone(), false);
        let mut rows = 0;
        let mut failures = Vec::new();
        for (actor, expected) in PERSON_MATRIX {
            for (route, want) in ROUTES.into_iter().zip(expected) {
                rows += 1;
                let got = person_decision(&rights, &pool, &fixture, actor, route).await;
                if got != want {
                    failures.push(format!(
                        "{} x {} -> {} ({want:?}), got {} ({got:?})",
                        actor.name(),
                        route.name(),
                        route.nest_outcome(want),
                        route.nest_outcome(got),
                    ));
                }
            }
        }
        assert_eq!(rows, 30, "one row per actor x person route");
        assert_rows("person routes", failures);
    })
    .await;
}

#[tokio::test]
async fn no_session_or_an_unknown_id_reveals_nothing() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let rights = RightsService::new(pool.clone(), false);
        assert_eq!(
            decide(rights.manager_for_session("not-a-session").await),
            Decision::NoSession,
            "no session x import -> 401"
        );
        let current = fixture.manager(&rights, Actor::Current).await.unwrap();
        let unknown = Uuid::from_u128(0x0123_4567_89ab_cdef_0123_4567_89ab_cdef);
        assert_eq!(
            decide(rights.managed(&current, PersonId(unknown)).await),
            NotFound,
            "current x read an unknown person -> 404, as for a person not managed"
        );
        assert_eq!(
            decide(rights.manager_of(&current, TeamId(unknown)).await),
            NotFound,
            "current x read an unknown team -> 404, as for a team not owned"
        );
        assert_eq!(
            decide(
                rights
                    .managed(&current, fixture.person(Actor::NPlus2))
                    .await
            ),
            NotFound,
            "current x read their own manager -> 404"
        );
    })
    .await;
}

#[tokio::test]
async fn an_expired_aged_out_or_ended_session_is_no_session() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let rights = RightsService::new(pool.clone(), false);
        let account = fixture.signed_in(Actor::Current).account;
        let open = |lifetime: u32| {
            let pool = pool.clone();
            async move {
                sessions::create_session(&pool, account, lifetime)
                    .await
                    .unwrap()
                    .token
            }
        };
        let expired = open(3600).await;
        sqlx::query("update core.session set created_at = now() - interval '2 hours', expires_at = now() - interval '1 second'")
            .execute(&pool)
            .await
            .unwrap();
        // Opened before the lifetime went to 1 h: not expired yet, but too old.
        let aged = open(7 * 24 * 3600).await;
        sqlx::query(
            "update core.session set created_at = now() - interval '2 hours'
             where expires_at > now()",
        )
        .execute(&pool)
        .await
        .unwrap();
        let ended = open(3600).await;
        assert!(sessions::delete_session(&pool, &ended).await.unwrap());
        let fresh = open(3600).await;
        for (case, token) in [
            ("expired", &expired),
            ("aged out", &aged),
            ("ended", &ended),
        ] {
            assert_eq!(
                decide(rights.manager_for_session(token).await),
                Decision::NoSession,
                "{case} session x import -> 401"
            );
        }
        assert_eq!(decide(rights.manager_for_session(&fresh).await), Allowed);
    })
    .await;
}

// ---------------------------------------------------------------------------------------------
// Team routes: current owns a team whose member is the target, and manages newcomer, who is in
// no team. Only the owner reaches the team; the others get 404 whatever they manage.

#[derive(Debug, Clone, Copy)]
enum TeamRoute {
    List,
    Read,
    Rename,
    AddMember,
    EndMembership,
    Create,
}

const TEAM_ROUTES: [TeamRoute; 6] = [
    TeamRoute::List,
    TeamRoute::Read,
    TeamRoute::Rename,
    TeamRoute::AddMember,
    TeamRoute::EndMembership,
    TeamRoute::Create,
];

impl TeamRoute {
    fn name(self) -> &'static str {
        match self {
            TeamRoute::List => "list",
            TeamRoute::Read => "read",
            TeamRoute::Rename => "rename",
            TeamRoute::AddMember => "add member",
            TeamRoute::EndMembership => "end membership",
            TeamRoute::Create => "create",
        }
    }

    fn nest_outcome(self, decision: Decision) -> &'static str {
        match (self, decision) {
            (_, Decision::NoSession) => "401",
            (_, Unlinked) => "403",
            (TeamRoute::List, Allowed) => "listed",
            (TeamRoute::List, NotFound) => "not listed",
            (TeamRoute::Read | TeamRoute::Rename, Allowed) => "200",
            (TeamRoute::AddMember | TeamRoute::Create, Allowed) => "201",
            (TeamRoute::EndMembership, Allowed) => "204",
            (_, NotFound) => "404",
        }
    }
}

const NOT_OWNER: [Decision; 6] = [NotFound, NotFound, NotFound, NotFound, NotFound, Allowed];

/// Route order: list, read, rename, add member, end membership, create.
const TEAM_MATRIX: [(Actor, [Decision; 6]); 5] = [
    (Actor::Current, [Allowed; 6]),
    (Actor::Previous, NOT_OWNER),
    (Actor::Other, NOT_OWNER),
    (Actor::NPlus2, NOT_OWNER),
    (Actor::Unlinked, [Unlinked; 6]),
];

struct TeamFixture {
    team: TeamId,
    newcomer: PersonId,
}

async fn build_team_fixture(pool: &PgPool, fixture: &Fixture) -> TeamFixture {
    let owner = fixture.person(Actor::Current).0;
    let team = teams::create_owned_team(pool, owner, "Team").await.unwrap();
    teams::add_team_member(
        pool,
        Membership {
            manager_id: owner,
            team_id: team.id,
            person_id: fixture.target.0,
        },
    )
    .await
    .unwrap();
    let newcomer = access::create_managed_person(pool, owner, "Newcomer", "newcomer@example.test")
        .await
        .unwrap();
    TeamFixture {
        team: TeamId(team.id),
        newcomer: PersonId(newcomer.id),
    }
}

async fn team_decision(
    rights: &RightsService,
    pool: &PgPool,
    fixture: &Fixture,
    team: &TeamFixture,
    actor: Actor,
    route: TeamRoute,
) -> Decision {
    let manager = match fixture.manager(rights, actor).await {
        Ok(manager) => manager,
        Err(error) => return decide::<()>(Err(error)),
    };
    match route {
        TeamRoute::List => {
            let owned = teams::list_owned_teams(pool, manager.person_id().0)
                .await
                .unwrap();
            if owned.iter().any(|row| row.id == team.team.0) {
                Allowed
            } else {
                NotFound
            }
        }
        TeamRoute::Read | TeamRoute::Rename | TeamRoute::EndMembership => {
            decide(rights.manager_of(&manager, team.team).await)
        }
        // The team first, so a non-owner learns nothing about the person.
        TeamRoute::AddMember => match rights.manager_of(&manager, team.team).await {
            Ok(_) => decide(rights.managed(&manager, team.newcomer).await),
            Err(error) => decide::<()>(Err(error)),
        },
        // Any linked manager creates a team, owned by them.
        TeamRoute::Create => Allowed,
    }
}

#[tokio::test]
async fn rights_matrix_team_routes() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let team = build_team_fixture(&pool, &fixture).await;
        let rights = RightsService::new(pool.clone(), false);
        let mut rows = 0;
        let mut failures = Vec::new();
        for (actor, expected) in TEAM_MATRIX {
            for (route, want) in TEAM_ROUTES.into_iter().zip(expected) {
                rows += 1;
                let got = team_decision(&rights, &pool, &fixture, &team, actor, route).await;
                if got != want {
                    failures.push(format!(
                        "{} x {} -> {} ({want:?}), got {} ({got:?})",
                        actor.name(),
                        route.name(),
                        route.nest_outcome(want),
                        route.nest_outcome(got),
                    ));
                }
            }
        }
        assert_eq!(rows, 30, "one row per actor x team route");
        assert_rows("team routes", failures);
    })
    .await;
}

#[tokio::test]
async fn previous_adding_the_target_to_their_own_team_is_not_found() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let rights = RightsService::new(pool.clone(), false);
        let previous = fixture.manager(&rights, Actor::Previous).await.unwrap();
        let own = teams::create_owned_team(&pool, previous.person_id().0, "Own")
            .await
            .unwrap();
        // The refusal must come from the lost attachment, not from a team not owned.
        assert!(rights.manager_of(&previous, TeamId(own.id)).await.is_ok());
        assert_eq!(
            decide(rights.managed(&previous, fixture.target).await),
            NotFound,
            "previous x add the target to their own team -> 404 (no longer their report)"
        );
    })
    .await;
}

#[tokio::test]
async fn handing_the_target_over_ends_their_membership_and_the_proofs() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let team = build_team_fixture(&pool, &fixture).await;
        let rights = RightsService::new(pool.clone(), false);
        let current = fixture.manager(&rights, Actor::Current).await.unwrap();
        let n_plus_2 = fixture.manager(&rights, Actor::NPlus2).await.unwrap();
        assert!(rights.managed(&current, fixture.target).await.is_ok());

        let owner = current.person_id().0;
        hand_over(&pool, fixture.target.0, owner, "nplus2@example.test").await;

        let members = teams::list_visible_members(&pool, owner, team.team.0)
            .await
            .unwrap();
        assert!(members.is_empty(), "current x hand over -> membership ends");
        assert_eq!(
            decide(rights.managed(&current, fixture.target).await),
            NotFound
        );
        assert_eq!(
            decide(rights.managed(&n_plus_2, fixture.target).await),
            Allowed
        );
        assert_eq!(
            decide(rights.manager_of(&n_plus_2, team.team).await),
            NotFound,
            "nPlus2 x read the team -> 404"
        );
    })
    .await;
}

// ---------------------------------------------------------------------------------------------
// Archived 1:1 notes: previous wrote the note, then handed the target over to current.

const ONE_ON_ONE: [(Actor, bool, bool); 8] = [
    // (reader, sharing, readable)
    (Actor::Previous, false, true),
    (Actor::Previous, true, true),
    (Actor::Current, false, false),
    (Actor::Current, true, true),
    (Actor::Other, false, false),
    (Actor::Other, true, false),
    (Actor::NPlus2, false, false),
    (Actor::NPlus2, true, false),
];

async fn readable(
    pool: &PgPool,
    fixture: &Fixture,
    reader: Actor,
    author: Actor,
    sharing: bool,
) -> bool {
    let rights = RightsService::new(pool.clone(), sharing);
    let reader = fixture.manager(&rights, reader).await.unwrap();
    let note = ArchivedOneOnOne {
        author: fixture.person(author),
        person: fixture.target,
    };
    match rights.archived_one_on_one(&reader, note).await {
        Ok(proof) => {
            assert_eq!(proof.reader(), reader.person_id());
            true
        }
        // Refused as NotFound: a probe cannot tell an unreadable note from none.
        Err(RightsError::NotFound) => false,
        Err(error) => panic!("unexpected rights error: {error}"),
    }
}

#[tokio::test]
async fn rights_matrix_archived_one_on_one() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let mut failures = Vec::new();
        for (reader, sharing, want) in ONE_ON_ONE {
            let got = readable(&pool, &fixture, reader, Actor::Previous, sharing).await;
            if got != want {
                failures.push(format!(
                    "{} x sharing {sharing} -> readable {want}, got {got}",
                    reader.name()
                ));
            }
        }
        assert_rows("archived 1:1 notes", failures);
        assert!(
            !readable(&pool, &fixture, Actor::Current, Actor::Other, true).await,
            "current x sharing true x author who never managed the target -> readable false"
        );
        assert!(
            !readable(&pool, &fixture, Actor::Previous, Actor::Current, true).await,
            "previous x sharing true x note by the current manager -> readable false"
        );
    })
    .await;
}
