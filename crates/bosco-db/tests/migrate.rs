//! The sqlx migrator over `packages/db/migrations`, and its handover from Drizzle's journal.
// The query helpers below are test code too; clippy.toml's in-tests allowance only covers
// `#[test]` functions.
#![allow(clippy::unwrap_used)]

mod common;

use std::time::Duration;

use bosco_db::{DbError, connect, migrate, migrate_with_lock_wait};
use common::{
    MIGRATION_COUNT, migrate_with_drizzle_up_to, migrate_with_nest, schema_dump, with_databases,
};
use sqlx::{Connection, PgConnection, PgPool, Row};

/// `(version, checksum)` of every row of `_sqlx_migrations`, in version order.
async fn sqlx_journal(pool: &PgPool) -> Vec<(i64, Vec<u8>, bool)> {
    sqlx::query("select version, checksum, success from _sqlx_migrations order by version")
        .fetch_all(pool)
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect()
}

async fn drizzle_journal(pool: &PgPool) -> Vec<(String, i64)> {
    sqlx::query("select hash, created_at from drizzle.__drizzle_migrations order by id")
        .fetch_all(pool)
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect()
}

async fn table_exists(pool: &PgPool, name: &str) -> bool {
    sqlx::query_scalar::<_, Option<String>>("select to_regclass($1)::text")
        .bind(name)
        .fetch_one(pool)
        .await
        .unwrap()
        .is_some()
}

async fn assert_fully_migrated(pool: &PgPool) {
    let journal = sqlx_journal(pool).await;
    let versions: Vec<i64> = journal.iter().map(|(version, ..)| *version).collect();
    assert_eq!(
        versions,
        (0..MIGRATION_COUNT).collect::<Vec<_>>(),
        "every migration recorded"
    );
    assert!(
        journal.iter().all(|(.., success)| *success),
        "every migration marked successful"
    );
    assert!(
        table_exists(pool, "core.audit_log").await,
        "the last migration's table exists"
    );
}

#[tokio::test]
async fn fresh_database_gets_every_migration() {
    with_databases(|[url]| async move {
        let pool = connect(&url).await.unwrap();
        migrate(&pool).await.unwrap();
        assert_fully_migrated(&pool).await;
        assert!(
            !table_exists(&pool, "drizzle.__drizzle_migrations").await,
            "no Drizzle journal"
        );
        pool.close().await;
    })
    .await;
}

#[tokio::test]
async fn nest_migrated_database_is_handed_over_without_rerunning_anything() {
    with_databases(|[url]| async move {
        migrate_with_nest(&url);
        let pool = connect(&url).await.unwrap();
        let drizzle_before = drizzle_journal(&pool).await;

        // A rerun of the first migration would fail: its tables already exist.
        migrate(&pool).await.unwrap();

        assert_fully_migrated(&pool).await;
        assert_eq!(
            drizzle_journal(&pool).await,
            drizzle_before,
            "Drizzle's journal untouched"
        );
        pool.close().await;
    })
    .await;
}

#[tokio::test]
async fn older_nest_install_is_handed_over_then_migrated_to_the_end() {
    with_databases(|[url]| async move {
        migrate_with_drizzle_up_to(&url, 7);
        let pool = connect(&url).await.unwrap();
        assert!(
            !table_exists(&pool, "core.audit_log").await,
            "0008 not applied yet"
        );

        migrate(&pool).await.unwrap();

        assert_fully_migrated(&pool).await;
        assert_eq!(
            drizzle_journal(&pool).await.len(),
            7,
            "Drizzle's journal untouched"
        );
        let recovery_key: Option<String> = sqlx::query_scalar(
            "select column_name::text from information_schema.columns \
             where table_schema = 'core' and table_name = 'manager_key' \
             and column_name = 'recovery_key'",
        )
        .fetch_optional(&pool)
        .await
        .unwrap();
        assert_eq!(
            recovery_key, None,
            "0007 ran: the recovery key column is gone"
        );
        pool.close().await;
    })
    .await;
}

#[tokio::test]
async fn rerun_is_a_no_op() {
    for nest_first in [false, true] {
        with_databases(move |[url]| async move {
            if nest_first {
                migrate_with_nest(&url);
            }
            let pool = connect(&url).await.unwrap();
            migrate(&pool).await.unwrap();
            let installed = |pool: PgPool| async move {
                sqlx::query("select version, installed_on::text from _sqlx_migrations")
                    .fetch_all(&pool)
                    .await
                    .unwrap()
                    .iter()
                    .map(|row| (row.get::<i64, _>(0), row.get::<String, _>(1)))
                    .collect::<Vec<_>>()
            };
            let before = installed(pool.clone()).await;

            migrate(&pool).await.unwrap();

            assert_eq!(
                installed(pool.clone()).await,
                before,
                "nest_first={nest_first}"
            );
            pool.close().await;
        })
        .await;
    }
}

#[tokio::test]
async fn concurrent_runs_serialise() {
    for nest_first in [false, true] {
        with_databases(move |[url]| async move {
            if nest_first {
                migrate_with_nest(&url);
            }
            let pools = [connect(&url).await.unwrap(), connect(&url).await.unwrap()];
            let third = connect(&url).await.unwrap();
            let (a, b, c) = tokio::join!(migrate(&pools[0]), migrate(&pools[1]), migrate(&third));
            for (index, outcome) in [a, b, c].into_iter().enumerate() {
                assert!(
                    outcome.is_ok(),
                    "run {index} (nest_first={nest_first}): {outcome:?}"
                );
            }
            assert_fully_migrated(&third).await;
            for pool in pools.iter().chain([&third]) {
                pool.close().await;
            }
        })
        .await;
    }
}

#[tokio::test]
async fn waits_for_the_lock_the_nest_migrator_takes() {
    with_databases(|[url]| async move {
        let mut holder = PgConnection::connect(&url).await.unwrap();
        sqlx::query("select pg_advisory_lock(hashtext('bosco.migrations'))")
            .execute(&mut holder)
            .await
            .unwrap();
        let pool = connect(&url).await.unwrap();
        let run = tokio::spawn({
            let pool = pool.clone();
            async move { migrate(&pool).await }
        });

        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!run.is_finished(), "the run waits while the lock is held");
        assert!(
            !table_exists(&pool, "core.organisation").await,
            "nothing migrated meanwhile"
        );

        holder.close().await.unwrap();
        run.await.unwrap().unwrap();
        assert_fully_migrated(&pool).await;
        pool.close().await;
    })
    .await;
}

#[tokio::test]
async fn gives_up_when_the_lock_stays_held() {
    with_databases(|[url]| async move {
        let mut holder = PgConnection::connect(&url).await.unwrap();
        sqlx::query("select pg_advisory_lock(hashtext('bosco.migrations'))")
            .execute(&mut holder)
            .await
            .unwrap();
        let pool = connect(&url).await.unwrap();

        let outcome = migrate_with_lock_wait(&pool, Duration::from_millis(200)).await;

        assert!(
            matches!(outcome, Err(DbError::MigrationLockTimeout)),
            "{outcome:?}"
        );
        assert!(
            !table_exists(&pool, "core.organisation").await,
            "nothing migrated"
        );
        holder.close().await.unwrap();
        pool.close().await;
    })
    .await;
}

#[tokio::test]
async fn failed_run_releases_the_lock() {
    with_databases(|[url]| async move {
        let pool = connect(&url).await.unwrap();
        // A table the first migration creates already exists, so that migration fails.
        sqlx::raw_sql("create schema core; create table core.organisation (id int)")
            .execute(&pool)
            .await
            .unwrap();
        assert!(matches!(migrate(&pool).await, Err(DbError::Migrate(_))));

        sqlx::raw_sql("drop schema core cascade")
            .execute(&pool)
            .await
            .unwrap();
        // A leaked lock makes this run give up rather than hang the test.
        migrate_with_lock_wait(&pool, Duration::from_secs(5))
            .await
            .unwrap();
        assert_fully_migrated(&pool).await;
        pool.close().await;
    })
    .await;
}

#[tokio::test]
async fn unknown_drizzle_migration_is_refused() {
    with_databases(|[url]| async move {
        migrate_with_nest(&url);
        let pool = connect(&url).await.unwrap();
        sqlx::raw_sql(
            "insert into drizzle.__drizzle_migrations (hash, created_at) values ('beef', 1)",
        )
        .execute(&pool)
        .await
        .unwrap();

        let outcome = migrate(&pool).await;

        assert!(
            matches!(&outcome, Err(DbError::UnknownDrizzleMigration { hash }) if hash == "beef"),
            "{outcome:?}"
        );
        assert!(
            !table_exists(&pool, "public._sqlx_migrations").await,
            "nothing recorded"
        );
        pool.close().await;
    })
    .await;
}

#[tokio::test]
async fn drizzle_journal_with_a_gap_is_refused() {
    with_databases(|[url]| async move {
        migrate_with_nest(&url);
        let pool = connect(&url).await.unwrap();
        // Remove 0003's row: 0004 onwards stay listed.
        sqlx::raw_sql(
            "delete from drizzle.__drizzle_migrations \
             where id = (select id from drizzle.__drizzle_migrations order by id offset 3 limit 1)",
        )
        .execute(&pool)
        .await
        .unwrap();

        let outcome = migrate(&pool).await;

        assert!(
            matches!(outcome, Err(DbError::DrizzleJournalGap { missing: 3 })),
            "{outcome:?}"
        );
        assert!(
            !table_exists(&pool, "public._sqlx_migrations").await,
            "nothing recorded"
        );
        pool.close().await;
    })
    .await;
}

#[tokio::test]
async fn nest_and_rust_migrations_give_the_same_schema() {
    with_databases(|[nest_url, rust_url]| async move {
        migrate_with_nest(&nest_url);
        let pool = connect(&rust_url).await.unwrap();
        migrate(&pool).await.unwrap();
        pool.close().await;

        let nest = schema_dump(&nest_url);
        let rust = schema_dump(&rust_url);
        assert!(
            nest.contains("CREATE TABLE core.audit_log"),
            "the dump holds the schema"
        );
        assert!(
            nest == rust,
            "schemas differ:\n--- nest\n{nest}\n--- rust\n{rust}"
        );
    })
    .await;
}
