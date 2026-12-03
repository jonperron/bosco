//! Bosco core data for the Rust backend: the Postgres pool and the migrator over the
//! migrations of `packages/db` (Drizzle's files, read as they are), and the core queries.

pub mod access;
pub mod accounts;
mod migrate;
pub mod people_lock;
pub mod sessions;

use std::time::Duration;

use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

pub use migrate::{migrate, migrate_with_lock_wait};

/// What can go wrong while opening or migrating the database.
#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("cannot reach the database: {0}")]
    Connect(#[source] sqlx::Error),
    #[error("database query failed: {0}")]
    Query(#[from] sqlx::Error),
    #[error("migration failed: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    /// Another migrator held the `bosco.migrations` lock past the wait limit.
    #[error("another instance held the migration lock too long; is one stuck mid-migration?")]
    MigrationLockTimeout,
    /// Drizzle's journal lists later migrations but not this one: not a history Drizzle writes.
    #[error("Drizzle's journal skips migration {missing}; refusing to hand it over")]
    DrizzleJournalGap { missing: i64 },
    /// Drizzle's journal lists a migration whose file is not among `packages/db/migrations`.
    #[error("Drizzle applied a migration this build does not know (sha256 {hash})")]
    UnknownDrizzleMigration { hash: String },
}

/// Opens a pool on `database_url`, the same `DATABASE_URL` the Nest API reads.
pub async fn connect(database_url: &str) -> Result<PgPool, DbError> {
    PgPoolOptions::new()
        // A finite wait: an unreachable host fails startup instead of hanging it (as in Nest).
        .acquire_timeout(Duration::from_secs(10))
        .connect(database_url)
        .await
        .map_err(DbError::Connect)
}

/// The constraint a Postgres error names (a unique index, a check, or the cycle trigger).
fn violated_constraint(error: &sqlx::Error) -> Option<&str> {
    error.as_database_error()?.constraint()
}
