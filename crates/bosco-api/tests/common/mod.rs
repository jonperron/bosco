//! Integration test support: a throwaway database on the compose Postgres, migrated by
//! `bosco_core::migrate`, dropped without FORCE (testing.md). Same helper as bosco-db's tests;
//! a test crate cannot share another crate's `tests/` module.
// A failed setup step should abort the test; clippy.toml's in-tests allowances do not reach a
// support module.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::future::Future;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sqlx::{AssertSqlSafe, Connection, PgConnection, PgPool};

fn unique_name() -> String {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("bosco_test_{}_{nanos:x}_{count}", std::process::id())
}

/// `base` with its database name replaced by `name`, query string kept.
fn with_database(base: &str, name: &str) -> String {
    let (before_query, query) = match base.split_once('?') {
        Some((head, query)) => (head, format!("?{query}")),
        None => (base, String::new()),
    };
    let (server, _) = before_query.rsplit_once('/').unwrap();
    format!("{server}/{name}{query}")
}

/// Throwaway databases served at once by the one Postgres every test process shares (a run
/// in another worktree included): a scenario may fill two 10-connection pools (core and
/// module) and the server takes 100 (`max_connections`, 3 kept for superusers), so 4 slots
/// use at most 4 x 21 = 84 of 97. A helper's body must not call another helper: nested, 4 such
/// scenarios at once would wait on each other forever.
const DATABASE_SLOTS: i32 = 4;
/// Advisory-lock class of those slots.
const DATABASE_SLOT_LOCK: i32 = 0x626f_7363;

/// An admin connection holding one of the [`DATABASE_SLOTS`]: a session lock, released when
/// the connection closes, also when the process dies. Waiting holds no connection.
async fn admin_holding_a_slot(base: &str) -> PgConnection {
    loop {
        let mut admin = PgConnection::connect(base).await.unwrap();
        for slot in 0..DATABASE_SLOTS {
            let taken: bool = sqlx::query_scalar("select pg_try_advisory_lock($1, $2)")
                .bind(DATABASE_SLOT_LOCK)
                .bind(slot)
                .fetch_one(&mut admin)
                .await
                .unwrap();
            if taken {
                return admin;
            }
        }
        admin.close().await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// Runs `body` with a pool on a fresh migrated database, then closes the pool and drops the
/// database, also when `body` panics. A leaked connection fails the (non-forced) drop.
#[allow(dead_code)] // not every test crate uses both helpers
pub async fn with_migrated_pool<F, Fut>(body: F)
where
    F: FnOnce(PgPool) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    with_migrated_database(|pool, _| body(pool)).await;
}

/// [`with_migrated_pool`], also handing `body` the database's connection string.
#[allow(dead_code)]
pub async fn with_migrated_database<F, Fut>(body: F)
where
    F: FnOnce(PgPool, String) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let base = std::env::var("DATABASE_URL")
        .expect("DATABASE_URL is required by the integration tests (see .env.example)");
    let name = unique_name();
    let mut admin = admin_holding_a_slot(&base).await;
    sqlx::query(AssertSqlSafe(format!(r#"CREATE DATABASE "{name}""#)))
        .execute(&mut admin)
        .await
        .unwrap();
    let url = with_database(&base, &name);
    // A spawned task turns a panic into a JoinError, so the close and drop below still run.
    let outcome = tokio::spawn(async move {
        let pool = bosco_core::connect(&url).await.unwrap();
        if let Err(error) = bosco_core::migrate(&pool).await {
            // Close before the panic, or the drop below races the pool's connections.
            pool.close().await;
            panic!("migrating the throwaway database failed: {error}");
        }
        let run = tokio::spawn(body(pool.clone(), url)).await;
        pool.close().await;
        if let Err(error) = run {
            std::panic::resume_unwind(error.into_panic());
        }
    })
    .await;
    // No FORCE: Postgres waits up to 5 s for backends still closing.
    let dropped = sqlx::query(AssertSqlSafe(format!(
        r#"DROP DATABASE IF EXISTS "{name}""#
    )))
    .execute(&mut admin)
    .await;
    let closed = admin.close().await;
    if let Err(error) = outcome {
        std::panic::resume_unwind(error.into_panic());
    }
    dropped.unwrap();
    closed.unwrap();
}
