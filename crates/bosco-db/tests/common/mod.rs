//! Integration test support: throwaway databases on the compose Postgres, the Nest (Drizzle)
//! migrator for comparison, and `pg_dump --schema-only`.
// Each test binary uses its own subset of these helpers; clippy.toml's in-tests allowances do
// not reach a support module, and a failed setup step should abort the test.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::future::Future;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sqlx::{AssertSqlSafe, Connection, PgConnection};

/// Number of files in `packages/db/migrations` (schema freeze: it does not change).
pub const MIGRATION_COUNT: i64 = 14;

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

/// Runs `body` with `N` empty databases, then drops them, also when `body` panics.
/// `body` must close every pool it opened: the drop is not forced (testing.md), so a leaked
/// connection fails it loudly instead of being killed.
pub async fn with_databases<const N: usize, F, Fut>(body: F)
where
    F: FnOnce([String; N]) -> Fut,
    Fut: Future<Output = ()> + Send + 'static,
{
    let base = base_url();
    let mut admin = PgConnection::connect(&base).await.unwrap();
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

/// Migrates `url` with the Nest migrator (`pnpm db:migrate`, Drizzle, `bosco.migrations` lock).
pub fn migrate_with_nest(url: &str) {
    run(
        Command::new("pnpm")
            .args(["--filter", "@bosco/db", "db:migrate"])
            .current_dir(workspace_root())
            .env("DATABASE_URL", url),
        "pnpm db:migrate",
    );
}

/// Seeds the demo data into `url` with the Nest seeder (`pnpm db:seed`).
pub fn seed_with_nest(url: &str) {
    run(
        Command::new("pnpm")
            .args(["--filter", "@bosco/db", "db:seed"])
            .current_dir(workspace_root())
            .env("DATABASE_URL", url),
        "pnpm db:seed",
    );
}

/// A file of the repository, read as text.
pub fn read_repo_file(path: &str) -> String {
    std::fs::read_to_string(workspace_root().join(path)).unwrap()
}

/// Migrates `url` with Drizzle up to the first `count` migrations only: an install that last
/// ran an older Nest release.
pub fn migrate_with_drizzle_up_to(url: &str, count: usize) {
    const SCRIPT: &str = r#"
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import pg from 'pg';
import { drizzle } from 'drizzle-orm/node-postgres';
import { migrate } from 'drizzle-orm/node-postgres/migrator';
const folder = mkdtempSync(join(tmpdir(), 'bosco-drizzle-'));
try {
  cpSync('migrations', folder, { recursive: true });
  const path = join(folder, 'meta/_journal.json');
  const journal = JSON.parse(readFileSync(path, 'utf8'));
  journal.entries = journal.entries.slice(0, Number(process.env.UP_TO));
  writeFileSync(path, JSON.stringify(journal));
  const client = new pg.Client({ connectionString: process.env.DATABASE_URL });
  await client.connect();
  try {
    await migrate(drizzle({ client }), { migrationsFolder: folder });
  } finally {
    await client.end();
  }
} finally {
  rmSync(folder, { recursive: true });
}
"#;
    run(
        Command::new("pnpm")
            .args([
                "--filter",
                "@bosco/db",
                "exec",
                "node",
                "--input-type=module",
                "-e",
                SCRIPT,
            ])
            .current_dir(workspace_root())
            .env("DATABASE_URL", url)
            .env("UP_TO", count.to_string()),
        "drizzle migrate (partial)",
    );
}

/// `pg_dump --schema-only` of `url` without the two migration journals, run in the
/// `postgres:19` image (compose and CI) so the dump format matches the server.
pub fn schema_dump(url: &str) -> String {
    let dump = run(
        Command::new("docker")
            .args([
                "run",
                "--rm",
                "--network=host",
                "-e",
                "DUMP_URL",
                "postgres:19",
                "sh",
                "-c",
            ])
            // The URL (and its password) stays off the docker command line.
            .arg(
                r#"exec pg_dump --schema-only --no-comments --exclude-schema=drizzle \
                  --exclude-table=public._sqlx_migrations -d "$DUMP_URL""#,
            )
            .env("DUMP_URL", url),
        "pg_dump",
    );
    dump.lines()
        // Random per-dump keys and version banners, not schema.
        .filter(|line| !line.starts_with("\\restrict") && !line.starts_with("\\unrestrict"))
        .filter(|line| !line.starts_with("-- Dumped "))
        .collect::<Vec<_>>()
        .join("\n")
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
