//! Integration test support: throwaway databases on the compose Postgres, migrated ones, and
//! the TypeScript demo seed.
// Each test binary uses its own subset of these helpers; clippy.toml's in-tests allowances do
// not reach a support module, and a failed setup step should abort the test.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::future::Future;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sqlx::{AssertSqlSafe, Connection, PgConnection};

/// Number of files in `crates/bosco-db/migrations`.
pub const MIGRATION_COUNT: i64 = 16;

fn base_url() -> String {
    std::env::var("DATABASE_URL")
        .expect("DATABASE_URL is required by the integration tests (see .env.example)")
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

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

/// Runs `body` with `N` empty databases, then drops them, also when `body` panics.
/// `body` must close every pool it opened: the drop is not forced (testing.md), so a leaked
/// connection fails it loudly instead of being killed.
pub async fn with_databases<const N: usize, F, Fut>(body: F)
where
    F: FnOnce([String; N]) -> Fut,
    Fut: Future<Output = ()> + Send + 'static,
{
    let base = base_url();
    let mut admin = admin_holding_a_slot(&base).await;
    let names: [String; N] = std::array::from_fn(|_| unique_name());
    for name in &names {
        sqlx::query(AssertSqlSafe(format!(r#"CREATE DATABASE "{name}""#)))
            .execute(&mut admin)
            .await
            .unwrap();
    }
    // A spawned task turns a panic into a JoinError, so the drop below still runs.
    let outcome = tokio::spawn(body(names.clone().map(|name| with_database(&base, &name)))).await;
    let mut dropped = Ok(());
    for name in &names {
        // No FORCE: Postgres waits up to 5 s for backends still closing.
        let dropping = sqlx::query(AssertSqlSafe(format!(
            r#"DROP DATABASE IF EXISTS "{name}""#
        )))
        .execute(&mut admin)
        .await;
        dropped = dropped.and(dropping.map(|_| ()));
    }
    let closed = admin.close().await;
    // The body's own failure first: a drop failing after it is only a consequence.
    if let Err(error) = outcome {
        std::panic::resume_unwind(error.into_panic());
    }
    dropped.unwrap();
    closed.unwrap();
}

fn run(command: &mut Command, what: &str) -> String {
    let output = command
        .output()
        .unwrap_or_else(|error| panic!("{what}: {error}"));
    assert!(
        output.status.success(),
        "{what} failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn seed_command(url: &str) -> Command {
    let mut command = Command::new("pnpm");
    command
        .args(["--filter", "@bosco/db", "db:seed"])
        .current_dir(workspace_root())
        .env("DATABASE_URL", url);
    command
}

/// Seeds the demo data into the already migrated `url` with the TypeScript seeder
/// (`pnpm db:seed`, `@bosco/db`).
pub fn seed_demo_data(url: &str) {
    run(&mut seed_command(url), "pnpm db:seed");
}

/// Runs the seeder like [`seed_demo_data`]; its stderr when it refused or failed.
pub fn try_seed_demo_data(url: &str) -> Result<(), String> {
    let output = seed_command(url).output().unwrap();
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).into_owned())
    }
}

/// A file of the repository, read as text.
pub fn read_repo_file(path: &str) -> String {
    std::fs::read_to_string(workspace_root().join(path)).unwrap()
}

/// Runs `body` with a pool on a fresh database migrated by `bosco_db::migrate`, and the
/// database's URL; closes the pool afterwards, also when `body` panics.
pub async fn with_migrated_pool<F, Fut>(body: F)
where
    F: FnOnce(sqlx::PgPool, String) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    with_databases(|[url]| async move {
        let pool = bosco_db::connect(&url).await.unwrap();
        bosco_db::migrate(&pool).await.unwrap();
        let outcome = tokio::spawn(body(pool.clone(), url)).await;
        pool.close().await;
        if let Err(error) = outcome {
            std::panic::resume_unwind(error.into_panic());
        }
    })
    .await;
}
