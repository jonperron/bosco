use std::collections::BTreeSet;
use std::time::Duration;

use sha2::{Digest, Sha256};
use sqlx::migrate::Migrator;
use sqlx::{Connection, PgConnection, PgPool};

use crate::DbError;

/// SQLSTATE `lock_not_available`, raised when `lock_timeout` expires.
pub(crate) const LOCK_NOT_AVAILABLE: &str = "55P03";

/// How long `migrate` waits for another instance's run; the migrations take seconds.
const LOCK_WAIT: Duration = Duration::from_secs(300);

/// The migrations of `packages/db/migrations`, embedded at build time. sqlx reads Drizzle's
/// files as they are: `NNNN_name.sql` gives version NNNN, the `meta/` folder is skipped, and
/// the `--> statement-breakpoint` markers are SQL comments inside one multi-statement script.
fn migrator() -> Migrator {
    let mut migrator = sqlx::migrate!("../../packages/db/migrations");
    // The `bosco.migrations` lock (taken by `migrate`) replaces sqlx's own per-database one.
    migrator.set_locking(false);
    migrator
}

/// Applies every pending migration of `packages/db/migrations`; safe to rerun.
///
/// Runs under the advisory lock the Nest migrator takes, so concurrent runs of either
/// implementation queue. A database Nest migrated is handed over first: the migrations in
/// Drizzle's journal are recorded as applied in `_sqlx_migrations`, with the sqlx checksum,
/// without running them. Drizzle's own table is left untouched, for a rollback to Nest.
///
/// A database this function migrates from empty has no Drizzle journal, so Nest cannot run on
/// it: rolling back such an install to Nest is not supported (decided 2026-12-03, no live
/// install exists).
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
                _ => DbError::Query(error),
            },
        )?;
    let migrator = migrator();
    if let Some(version) = last_drizzle_version(&mut conn, &migrator).await? {
        // `run_direct` is what `skip` and `run` call; through `Acquire` the future is not `Send`
        // (sqlx's own note on `run_direct`), and the API spawns it.
        migrator.run_direct(Some(version), &mut conn, true).await?;
    }
    migrator.run_direct(None, &mut conn, false).await?;
    // Closing the connection releases the lock; on an error above, dropping it does too.
    conn.close().await?;
    Ok(())
}

/// The highest version among the migrations Drizzle's journal lists, matched by the sha256
/// of the file Drizzle stores; `None` when Drizzle never migrated this database.
async fn last_drizzle_version(
    conn: &mut PgConnection,
    migrator: &Migrator,
) -> Result<Option<i64>, DbError> {
    // Runtime queries: Drizzle's journal is not part of the schema `query!` is checked against,
    // and may not exist at all.
    let journal: Option<String> =
        sqlx::query_scalar("select to_regclass('drizzle.__drizzle_migrations')::text")
            .fetch_one(&mut *conn)
            .await?;
    if journal.is_none() {
        return Ok(None);
    }
    let hashes: Vec<String> = sqlx::query_scalar("select hash from drizzle.__drizzle_migrations")
        .fetch_all(&mut *conn)
        .await?;
    let mut applied = BTreeSet::new();
    for hash in hashes {
        let version = migrator
            .iter()
            .find(|migration| sha256_hex(migration.sql.as_str()) == hash)
            .map(|migration| migration.version)
            .ok_or(DbError::UnknownDrizzleMigration { hash })?;
        applied.insert(version);
    }
    let Some(&last) = applied.last() else {
        return Ok(None);
    };
    // Skipping up to `last` marks every earlier file applied: refuse if Drizzle missed one.
    let missing = migrator
        .iter()
        .map(|migration| migration.version)
        .find(|version| *version < last && !applied.contains(version));
    match missing {
        Some(missing) => Err(DbError::DrizzleJournalGap { missing }),
        None => Ok(Some(last)),
    }
}

/// Drizzle's migration hash: lowercase hex sha256 of the whole file.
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
    fn reads_every_drizzle_migration_in_order() {
        let migrator = migrator();
        let versions: Vec<i64> = migrator.iter().map(|migration| migration.version).collect();
        assert_eq!(versions, (0..13).collect::<Vec<_>>());
        let first = migrator.iter().next().unwrap();
        assert_eq!(first.description, "core schema");
        assert!(first.sql.as_str().contains("--> statement-breakpoint"));
    }

    #[test]
    fn hashes_like_drizzle() {
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
