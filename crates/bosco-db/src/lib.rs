//! Bosco core data for the Rust backend: the Postgres pool and the migrator over the
//! migrations of `packages/db` (Drizzle's files, read as they are), and the core queries.

pub mod access;
pub mod accounts;
pub mod audit_log;
pub mod csv;
mod error;
pub mod jobs;
pub mod managed_people_import;
pub mod manager_keys;
mod migrate;
pub mod modules;
pub mod people_import;
pub mod people_lock;
pub mod person_erase;
pub mod person_export;
pub mod sessions;
pub mod teams;

use std::time::Duration;

use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;

pub use error::{DriverError, MigrationError};
pub use migrate::{migrate, migrate_with_lock_wait};

/// What can go wrong while opening or migrating the database.
#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("cannot reach the database: {0}")]
    Connect(#[source] DriverError),
    #[error("database query failed: {0}")]
    Query(#[from] DriverError),
    #[error("migration failed: {0}")]
    Migrate(#[from] MigrationError),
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

impl From<sqlx::Error> for DbError {
    fn from(error: sqlx::Error) -> Self {
        Self::Query(error.into())
    }
}

impl From<sqlx::migrate::MigrateError> for DbError {
    fn from(error: sqlx::migrate::MigrateError) -> Self {
        Self::Migrate(error.into())
    }
}

/// Opens a pool on `database_url`, the same `DATABASE_URL` the Nest API reads.
pub async fn connect(database_url: &str) -> Result<PgPool, DbError> {
    PgPoolOptions::new()
        // A finite wait: an unreachable host fails startup instead of hanging it (as in Nest).
        .acquire_timeout(Duration::from_secs(10))
        .connect(database_url)
        .await
        .map_err(|error| DbError::Connect(error.into()))
}

/// The constraint a Postgres error names (a unique index, a check, or the cycle trigger).
fn violated_constraint(error: &sqlx::Error) -> Option<&str> {
    error.as_database_error()?.constraint()
}
