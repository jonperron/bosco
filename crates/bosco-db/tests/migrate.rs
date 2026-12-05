//! The sqlx migrator over `crates/bosco-db/migrations`.
// The query helpers below are test code too; clippy.toml's in-tests allowance only covers
// `#[test]` functions.
#![allow(clippy::unwrap_used)]

mod common;

use std::time::Duration;

use bosco_db::{DbError, connect, migrate, migrate_with_lock_wait};
use common::{MIGRATION_COUNT, with_databases};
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

async fn table_exists(pool: &PgPool, name: &str) -> bool {
    sqlx::query_scalar::<_, Option<String>>("select to_regclass($1)::text")
        .bind(name)
        .fetch_one(pool)
        .await
        .unwrap()
        .is_some()
}

async fn schema_exists(pool: &PgPool, name: &str) -> bool {
    sqlx::query_scalar::<_, Option<String>>("select to_regnamespace($1)::text")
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
        "a late migration's table exists"
    );
}

#[tokio::test]
async fn fresh_database_gets_every_migration() {
    with_databases(|[url]| async move {
        let pool = connect(&url).await.unwrap();
        migrate(&pool).await.unwrap();
        assert_fully_migrated(&pool).await;
        pool.close().await;
    })
    .await;
}

#[tokio::test]
async fn nest_leftovers_are_dropped() {
    with_databases(|[url]| async move {
        let pool = connect(&url).await.unwrap();
        // What the Nest image left behind: pg-boss's schema and Drizzle's journal.
        sqlx::raw_sql(
            "create schema pgboss; create table pgboss.job (id int); \
             create schema drizzle; \
             create table drizzle.__drizzle_migrations (id serial, hash text, created_at bigint)",
        )
        .execute(&pool)
        .await
        .unwrap();

        migrate(&pool).await.unwrap();

        assert_fully_migrated(&pool).await;
        assert!(
            !schema_exists(&pool, "pgboss").await,
            "pg-boss schema dropped"
        );
        assert!(
            !schema_exists(&pool, "drizzle").await,
            "Drizzle journal and schema dropped"
        );
        pool.close().await;
    })
    .await;
}

#[tokio::test]
async fn rerun_is_a_no_op() {
    with_databases(|[url]| async move {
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

        assert_eq!(installed(pool.clone()).await, before);
        pool.close().await;
    })
    .await;
}

#[tokio::test]
async fn concurrent_runs_serialise() {
    with_databases(|[url]| async move {
        let pools = [connect(&url).await.unwrap(), connect(&url).await.unwrap()];
        let third = connect(&url).await.unwrap();
        let (a, b, c) = tokio::join!(migrate(&pools[0]), migrate(&pools[1]), migrate(&third));
        for (index, outcome) in [a, b, c].into_iter().enumerate() {
            assert!(outcome.is_ok(), "run {index}: {outcome:?}");
        }
        assert_fully_migrated(&third).await;
        for pool in pools.iter().chain([&third]) {
            pool.close().await;
        }
    })
    .await;
}

#[tokio::test]
async fn waits_while_the_migration_lock_is_held() {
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
