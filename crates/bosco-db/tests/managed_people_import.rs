//! One manager's people import, case for case with
//! `packages/db/test/managed-people-import.integration.test.ts`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::future::Future;

use bosco_db::access::{create_managed_person, is_managed_by, list_managed_persons};
use bosco_db::managed_people_import::{
    ManagedImportError, ManagedImportResult, ManagedPersonInput, import_managed_people,
};
use common::with_migrated_pool;
use sqlx::{Connection, PgConnection, PgPool};
use uuid::Uuid;

// Fictitious records on the reserved example.test domain (RFC 2606).
struct Fixture {
    pool: PgPool,
    url: String,
    manager_id: Uuid,
    other_id: Uuid,
}

async fn person(pool: &PgPool, name: &str, email: &str) -> Uuid {
    sqlx::query_scalar("insert into core.person (display_name, email) values ($1, $2) returning id")
        .bind(name)
        .bind(email)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// The TypeScript suite's `beforeEach`: a manager who manages Mine, another who manages Theirs.
async fn with_fixture<F, Fut>(body: F)
where
    F: FnOnce(Fixture) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    with_migrated_pool(|pool, url| async move {
        let manager_id = person(&pool, "Manager", "manager@example.test").await;
        let other_id = person(&pool, "Other", "other@example.test").await;
        create_managed_person(&pool, manager_id, "Mine", "mine@example.test")
            .await
            .unwrap();
        create_managed_person(&pool, other_id, "Theirs", "theirs@example.test")
            .await
            .unwrap();
        body(Fixture {
            pool,
            url,
            manager_id,
            other_id,
        })
        .await;
    })
    .await;
}

fn input(display_name: &str, email: &str) -> ManagedPersonInput {
    ManagedPersonInput {
        display_name: display_name.to_owned(),
        email: email.to_owned(),
    }
}

async fn display_name_of(pool: &PgPool, email: &str) -> Option<String> {
    sqlx::query_scalar("select display_name from core.person where email = $1")
        .bind(email)
        .fetch_optional(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn creates_people_attached_to_the_manager_and_renames_those_they_manage() {
    with_fixture(|fixture| async move {
        let Fixture {
            pool, manager_id, ..
        } = fixture;
        create_managed_person(&pool, manager_id, "Also", "also@example.test")
            .await
            .unwrap();
        let result = import_managed_people(
            &pool,
            manager_id,
            &[
                input("Mine Renamed", "MINE@example.test"),
                input("New", "new@example.test"),
                input("Also Renamed", "also@example.test"),
            ],
        )
        .await
        .unwrap();
        assert_eq!(
            result,
            ManagedImportResult {
                created: 1,
                updated: 2
            }
        );
        let names: Vec<String> = list_managed_persons(&pool, manager_id)
            .await
            .unwrap()
            .into_iter()
            .map(|row| row.display_name)
            .collect();
        assert_eq!(names, ["Also Renamed", "Mine Renamed", "New"]);
    })
    .await;
}

#[tokio::test]
async fn refuses_the_whole_import_on_people_the_manager_does_not_manage_by_row_index() {
    with_fixture(|fixture| async move {
        let Fixture {
            pool,
            manager_id,
            other_id,
            ..
        } = fixture;
        let error = import_managed_people(
            &pool,
            manager_id,
            &[
                input("New", "new@example.test"),
                input("Stolen", "theirs@example.test"),
                input("Unattached", "other@example.test"),
                input("Myself", "manager@example.test"),
            ],
        )
        .await
        .unwrap_err();
        let ManagedImportError::NotManaged { indexes } = error else {
            panic!("expected NotManaged: {error:?}");
        };
        assert_eq!(indexes, [1, 2, 3]);
        assert_eq!(display_name_of(&pool, "new@example.test").await, None);
        assert_eq!(
            display_name_of(&pool, "theirs@example.test")
                .await
                .as_deref(),
            Some("Theirs")
        );
        let theirs: Uuid =
            sqlx::query_scalar("select id from core.person where email = 'theirs@example.test'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!(is_managed_by(&pool, theirs, other_id).await.unwrap());
    })
    .await;
}

#[tokio::test]
async fn gives_up_with_a_503_class_error_when_a_statement_runs_past_its_bound() {
    with_fixture(|fixture| async move {
        let Fixture {
            pool,
            url,
            manager_id,
            ..
        } = fixture;
        let mut holder = PgConnection::connect(&url).await.unwrap();
        // A row lock on the person the import renames, without the people lock.
        sqlx::query("begin").execute(&mut holder).await.unwrap();
        sqlx::query("select 1 from core.person where email = 'mine@example.test' for update")
            .execute(&mut holder)
            .await
            .unwrap();
        let outcome =
            import_managed_people(&pool, manager_id, &[input("Blocked", "mine@example.test")])
                .await;
        sqlx::query("rollback").execute(&mut holder).await.unwrap();
        holder.close().await.unwrap();
        let error = outcome.unwrap_err();
        assert!(matches!(error, ManagedImportError::Timeout), "{error:?}");
        assert_eq!(
            display_name_of(&pool, "mine@example.test").await.as_deref(),
            Some("Mine")
        );
    })
    .await;
}

#[tokio::test]
async fn imports_nothing_from_no_rows() {
    with_fixture(|fixture| async move {
        let result = import_managed_people(&fixture.pool, fixture.manager_id, &[])
            .await
            .unwrap();
        assert_eq!(result, ManagedImportResult::default());
    })
    .await;
}
