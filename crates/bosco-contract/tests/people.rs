//! The people service against a real database (port of `apps/api/test/people/
//! people.integration.test.ts` and `people-import.integration.test.ts`, service side: the HTTP
//! cases, 400 bodies, 401, 403 Origin and 415, come with the routes). Fictitious records on
//! example.test (RFC 2606).

// A failed setup step aborts the test; clippy.toml's in-tests allowances do not reach helpers.
#![allow(clippy::unwrap_used, clippy::panic)]

#[allow(dead_code)]
mod common;

use bosco_contract::people::{PeopleError, PeopleService};
use bosco_contract::people_csv::{PeopleCsvProblem, PeopleCsvProblemCode};
use bosco_contract::validation::{Email, Name};
use bosco_contract::{Managed, ManagerContext, PersonId, RightsService};
use bosco_db::access;
use common::fixture::{Actor, Fixture, build_fixture};
use common::with_migrated_pool;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

struct Setup {
    pool: PgPool,
    rights: RightsService,
    people: PeopleService,
    fixture: Fixture,
}

impl Setup {
    async fn new(pool: PgPool) -> Self {
        let fixture = build_fixture(&pool).await;
        Self {
            rights: RightsService::new(pool.clone(), false),
            people: PeopleService::new(pool.clone()),
            pool,
            fixture,
        }
    }

    async fn manager(&self, actor: Actor) -> ManagerContext {
        self.fixture.manager(&self.rights, actor).await.unwrap()
    }

    async fn managed(&self, actor: Actor, person: PersonId) -> Managed<PersonId> {
        let manager = self.manager(actor).await;
        self.rights.managed(&manager, person).await.unwrap()
    }

    async fn is_managed_by(&self, person: PersonId, actor: Actor) -> bool {
        access::is_managed_by(&self.pool, person.0, self.fixture.person(actor).0)
            .await
            .unwrap()
    }

    async fn hand_over(
        &self,
        person: &Managed<PersonId>,
        to_email: &str,
    ) -> Result<(), PeopleError> {
        let mut tx = self.pool.begin().await.unwrap();
        PeopleService::hand_over(&mut tx, person, &email(to_email)).await?;
        tx.commit().await.unwrap();
        Ok(())
    }

    async fn import(&self, csv: &str) -> Result<(usize, usize), PeopleError> {
        let manager = self.manager(Actor::Current).await;
        let result = self.people.import_csv(&manager, csv).await?;
        Ok((result.created, result.updated))
    }

    async fn person_count(&self) -> i64 {
        sqlx::query_scalar("select count(*) from core.person")
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn name_of(&self, email: &str) -> String {
        sqlx::query_scalar("select display_name from core.person where lower(email) = lower($1)")
            .bind(email)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

fn name(raw: &str) -> Name {
    Name::parse(raw).unwrap()
}

fn email(raw: &str) -> Email {
    Email::parse(raw).unwrap()
}

/// Holds the people-writes lock, as a concurrent import would, until the transaction ends.
async fn hold_people_lock(pool: &PgPool) -> Transaction<'static, Postgres> {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("select pg_advisory_xact_lock(hashtext('bosco.people_import'))")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx
}

fn problems(result: Result<(usize, usize), PeopleError>) -> Vec<(usize, PeopleCsvProblemCode)> {
    match result {
        Err(PeopleError::CsvInvalid { problems }) => problems
            .into_iter()
            .map(|PeopleCsvProblem { line, code }| (line, code))
            .collect(),
        other => panic!("expected a refused CSV, got {other:?}"),
    }
}

#[tokio::test]
async fn creates_a_person_managed_by_the_caller_and_lists_them_by_name() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let current = setup.manager(Actor::Current).await;
        let created = setup
            .people
            .create(&current, &name("  Alpha  "), &email("alpha@example.test"))
            .await
            .unwrap();
        assert_eq!(created.display_name, "Alpha", "trimmed");
        assert!(
            setup
                .is_managed_by(PersonId(created.id), Actor::Current)
                .await,
            "managed by the caller"
        );
        let names: Vec<String> = setup
            .people
            .list(&current)
            .await
            .unwrap()
            .into_iter()
            .map(|person| person.display_name)
            .collect();
        assert_eq!(names, ["Alpha", "Target"], "by name, own people only");
        let other = setup.manager(Actor::Other).await;
        assert!(
            setup.people.list(&other).await.unwrap().is_empty(),
            "another manager sees none of them"
        );
    })
    .await;
}

#[tokio::test]
async fn reads_and_updates_only_the_fields_given() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let target = setup.managed(Actor::Current, setup.fixture.target).await;
        assert_eq!(
            setup.people.read(&target).await.unwrap().display_name,
            "Target",
            "read"
        );
        let renamed = setup
            .people
            .update(&target, Some(&name("Renamed")), None)
            .await
            .unwrap();
        assert_eq!(
            (renamed.display_name.as_str(), renamed.email.as_str()),
            ("Renamed", "target@example.test"),
            "only the name changed"
        );
        let unchanged = setup.people.update(&target, None, None).await.unwrap();
        assert_eq!(
            unchanged.display_name, "Renamed",
            "an empty change keeps everything"
        );
    })
    .await;
}

#[tokio::test]
async fn refuses_an_email_another_person_holds_on_create_and_update() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let current = setup.manager(Actor::Current).await;
        let taken = setup
            .people
            .create(&current, &name("Copy"), &email("TARGET@example.test"))
            .await;
        assert!(
            matches!(taken, Err(PeopleError::EmailTaken)),
            "create: {taken:?}"
        );
        let created = setup
            .people
            .create(
                &current,
                &name("Other"),
                &email("other.person@example.test"),
            )
            .await
            .unwrap();
        let proof = setup.managed(Actor::Current, PersonId(created.id)).await;
        let taken = setup
            .people
            .update(&proof, None, Some(&email("target@EXAMPLE.test")))
            .await;
        assert!(
            matches!(taken, Err(PeopleError::EmailTaken)),
            "update: {taken:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn refuses_a_change_of_email_of_a_person_who_signs_in() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let current = setup.fixture.person(Actor::Current);
        let proof = setup.managed(Actor::NPlus2, current).await;
        let squat = setup
            .people
            .update(&proof, None, Some(&email("squat@example.test")))
            .await;
        assert!(
            matches!(squat, Err(PeopleError::LinkedPersonEmail)),
            "{squat:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn a_proof_made_before_a_handover_reaches_nothing_after_it() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let stale = setup.managed(Actor::Current, setup.fixture.target).await;
        let moving = setup.managed(Actor::Current, setup.fixture.target).await;
        setup
            .hand_over(&moving, "other@example.test")
            .await
            .unwrap();

        let read = setup.people.read(&stale).await;
        assert!(
            matches!(read, Err(PeopleError::NotManaged)),
            "read: {read:?}"
        );
        let update = setup.people.update(&stale, Some(&name("Late")), None).await;
        assert!(
            matches!(update, Err(PeopleError::NotManaged)),
            "update: {update:?}"
        );
        let again = setup.hand_over(&stale, "previous@example.test").await;
        assert!(
            matches!(again, Err(PeopleError::NotManaged)),
            "handover: {again:?}"
        );
        assert_eq!(
            setup.name_of("target@example.test").await,
            "Target",
            "unchanged"
        );
    })
    .await;
}

#[tokio::test]
async fn hands_over_to_a_manager_named_by_email_in_any_case() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let target = setup.managed(Actor::Current, setup.fixture.target).await;
        setup
            .hand_over(&target, " Other@Example.TEST ")
            .await
            .unwrap();
        assert!(
            setup
                .is_managed_by(setup.fixture.target, Actor::Other)
                .await,
            "other has them"
        );
        assert!(
            !setup
                .is_managed_by(setup.fixture.target, Actor::Current)
                .await,
            "the caller lost them"
        );
    })
    .await;
}

#[tokio::test]
async fn refuses_a_handover_to_anyone_but_another_signed_in_manager_with_one_answer() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let cases = [
            (
                "the person handed over, who has no account",
                "target@example.test",
            ),
            ("an account linked to no person", "unlinked@example.test"),
            ("an unknown email", "nobody@example.test"),
            ("the caller themselves", "CURRENT@example.test"),
        ];
        let mut failures = Vec::new();
        for (case, to_email) in cases {
            let target = setup.managed(Actor::Current, setup.fixture.target).await;
            let refused = setup.hand_over(&target, to_email).await;
            if !matches!(refused, Err(PeopleError::NewManagerNotEligible)) {
                failures.push(format!("{case}: {refused:?}"));
            }
        }
        common::fixture::assert_rows("handover refusals", failures);
        assert!(
            setup
                .is_managed_by(setup.fixture.target, Actor::Current)
                .await,
            "still the caller's"
        );
    })
    .await;
}

#[tokio::test]
async fn refuses_a_handover_to_a_manager_who_reports_to_the_person() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        sqlx::query("insert into core.manager_attachment (person_id, manager_id) values ($1, $2)")
            .bind(setup.fixture.person(Actor::Other).0)
            .bind(setup.fixture.target.0)
            .execute(&setup.pool)
            .await
            .unwrap();
        let target = setup.managed(Actor::Current, setup.fixture.target).await;
        let cycle = setup.hand_over(&target, "other@example.test").await;
        assert!(matches!(cycle, Err(PeopleError::ManagerCycle)), "{cycle:?}");
        assert!(
            setup
                .is_managed_by(setup.fixture.target, Actor::Current)
                .await,
            "still the caller's"
        );
    })
    .await;
}

#[tokio::test]
async fn answers_busy_while_another_people_write_holds_the_lock() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let target = setup.managed(Actor::Current, setup.fixture.target).await;
        let current = setup.manager(Actor::Current).await;
        let holder = hold_people_lock(&setup.pool).await;
        let update = setup
            .people
            .update(&target, Some(&name("Blocked")), None)
            .await;
        let create = setup
            .people
            .create(&current, &name("Blocked"), &email("blocked@example.test"))
            .await;
        let import = setup
            .import("display_name,email\nBlocked,blocked@example.test\n")
            .await;
        holder.rollback().await.unwrap();
        assert!(
            matches!(update, Err(PeopleError::Busy)),
            "update: {update:?}"
        );
        assert!(
            matches!(create, Err(PeopleError::Busy)),
            "create: {create:?}"
        );
        assert!(
            matches!(import, Err(PeopleError::Busy)),
            "import: {import:?}"
        );
        assert_eq!(
            setup.name_of("target@example.test").await,
            "Target",
            "nothing written"
        );
    })
    .await;
}

#[tokio::test]
async fn imports_new_people_and_renames_the_ones_the_importer_manages() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let csv = "email,display_name\r\nTARGET@example.test,Target Renamed\r\n\
                   new@example.test,  New One  \r\n";
        assert_eq!(setup.import(csv).await.unwrap(), (1, 1), "created, updated");
        assert_eq!(
            setup.name_of("target@example.test").await,
            "Target Renamed",
            "renamed"
        );
        assert_eq!(
            setup.name_of("new@example.test").await,
            "New One",
            "trimmed"
        );
        let created: Uuid = sqlx::query_scalar("select id from core.person where email = $1")
            .bind("new@example.test")
            .fetch_one(&setup.pool)
            .await
            .unwrap();
        assert!(
            setup.is_managed_by(PersonId(created), Actor::Current).await,
            "managed by the importer"
        );
    })
    .await;
}

#[tokio::test]
async fn refuses_the_whole_file_when_a_row_names_someone_else_s_person() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let before = setup.person_count().await;
        let csv = "display_name,email\nFresh,fresh@example.test\nHijack,previous@example.test\n\
                   X,other@example.test";
        assert_eq!(
            problems(setup.import(csv).await),
            [(3, PeopleCsvProblemCode::NotManaged)],
            "first foreign line only"
        );
        assert_eq!(setup.person_count().await, before, "nothing created");
        assert_eq!(
            setup.name_of("previous@example.test").await,
            "previous",
            "not renamed"
        );
    })
    .await;
}

#[tokio::test]
async fn refuses_the_manager_of_the_importer() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let result = setup
            .import("display_name,email\nBoss,nplus2@example.test\n")
            .await;
        assert_eq!(
            problems(result),
            [(2, PeopleCsvProblemCode::NotManaged)],
            "n+2"
        );
    })
    .await;
}

#[tokio::test]
async fn checks_the_file_before_the_database() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let before = setup.person_count().await;
        let header = setup
            .import("display_name,email,manager_email\nNew,new@example.test,other@example.test\n")
            .await;
        assert_eq!(
            problems(header),
            [(1, PeopleCsvProblemCode::InvalidHeader)],
            "header"
        );
        let rows = setup
            .import("display_name,email\nA,\nB,  \nOk,ok@example.test\n")
            .await;
        assert_eq!(
            problems(rows),
            [
                (2, PeopleCsvProblemCode::EmailInvalid),
                (3, PeopleCsvProblemCode::EmailInvalid),
            ],
            "rows"
        );
        assert_eq!(setup.person_count().await, before, "nothing created");
    })
    .await;
}

#[tokio::test]
async fn refuses_a_file_over_one_mebibyte_without_reading_it() {
    with_migrated_pool(|pool| async move {
        let setup = Setup::new(pool).await;
        let csv = format!("display_name,email\n{}", "x".repeat(1024 * 1024));
        let result = setup.import(&csv).await;
        assert!(
            matches!(result, Err(PeopleError::CsvTooLarge)),
            "{result:?}"
        );
    })
    .await;
}
