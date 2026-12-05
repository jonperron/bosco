use std::time::Duration;

use sha2::{Digest, Sha256};
use sqlx::migrate::Migrator;
use sqlx::{Connection, PgPool};

use crate::DbError;

/// SQLSTATE `lock_not_available`, raised when `lock_timeout` expires.
pub(crate) const LOCK_NOT_AVAILABLE: &str = "55P03";

/// How long `migrate` waits for another instance's run; the migrations take seconds.
const LOCK_WAIT: Duration = Duration::from_secs(300);

/// The core migrations of `crates/bosco-db/migrations`, embedded at build time: `NNNN_name.sql`
/// gives version NNNN. The older files keep Drizzle's `--> statement-breakpoint` markers, SQL
/// comments inside one multi-statement script.
fn migrator() -> Migrator {
    let mut migrator = sqlx::migrate!("./migrations");
    // The `bosco.migrations` lock (taken by `migrate`) replaces sqlx's own per-database one.
    migrator.set_locking(false);
    migrator
}

/// Applies every pending core migration; safe to rerun.
///
/// Runs under the `bosco.migrations` advisory lock, so concurrent instances queue: one
/// migrates, the others then find nothing left to do.
pub async fn migrate(pool: &PgPool) -> Result<(), DbError> {
    migrate_with_lock_wait(pool, LOCK_WAIT).await
}

/// `migrate`, giving up with [`DbError::MigrationLockTimeout`] after `max_wait` on the lock.
pub async fn migrate_with_lock_wait(pool: &PgPool, max_wait: Duration) -> Result<(), DbError> {
    // A session lock belongs to one connection: the whole run uses this one, off the pool.
    let mut conn = pool.acquire().await?.detach();
    // lock_timeout bounds the advisory lock wait, and each migration's lock waits: one blocked
    // past it rolls back its own transaction and fails the run, releasing the lock.
    sqlx::query("select set_config('lock_timeout', $1, false)")
        .bind(format!("{}ms", max_wait.as_millis().max(1))) // 0 would mean no limit
        .execute(&mut conn)
        .await?;
    sqlx::query("select pg_advisory_lock(hashtext('bosco.migrations'))")
        .execute(&mut conn)
        .await
        .map_err(
            |error| match error.as_database_error().and_then(|db| db.code()) {
                Some(code) if code == LOCK_NOT_AVAILABLE => DbError::MigrationLockTimeout,
                _ => DbError::from(error),
            },
        )?;
    // `run_direct` is what `run` calls; through `Acquire` the future is not `Send` (sqlx's own
    // note on `run_direct`), and the API spawns it.
    migrator().run_direct(None, &mut conn, false).await?;
    // Closing the connection releases the lock; on an error above, dropping it does too.
    conn.close().await?;
    Ok(())
}

/// Lowercase hex sha256 of `sql`: a session token's key, a module migration's hash.
pub(crate) fn sha256_hex(sql: &str) -> String {
    Sha256::digest(sql.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_core_migration_in_order() {
        let migrator = migrator();
        let versions: Vec<i64> = migrator.iter().map(|migration| migration.version).collect();
        assert_eq!(versions, (0..16).collect::<Vec<_>>());
        let first = migrator.iter().next().unwrap();
        assert_eq!(first.description, "core schema");
        assert!(first.sql.as_str().contains("--> statement-breakpoint"));
    }

    #[test]
    fn hashes_to_lowercase_hex() {
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
