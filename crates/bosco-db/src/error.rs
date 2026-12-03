//! A driver error that is safe to print: the detail Postgres sends back can quote row values
//! (a unique violation quotes the email), and connection errors can quote the database URL.

use std::fmt;

use sqlx::migrate::MigrateError;

/// A `sqlx::Error` whose `Display` and `Debug` show only its kind, SQLSTATE and constraint
/// name, never the driver's message, detail or parameter values. [`DriverError::get`] gives
/// the original error to code that needs to inspect it; it is not exposed as `source()`, so an
/// error-chain printer cannot reach the detail either.
pub struct DriverError(sqlx::Error);

impl DriverError {
    /// The original error, for programmatic checks only: never print it.
    pub fn get(&self) -> &sqlx::Error {
        &self.0
    }

    /// The SQLSTATE of a database error.
    pub fn code(&self) -> Option<String> {
        self.0
            .as_database_error()
            .and_then(|db| db.code())
            .map(|code| code.into_owned())
    }

    /// The constraint a database error names (a unique index, a check, or a trigger's).
    pub fn constraint(&self) -> Option<&str> {
        self.0.as_database_error()?.constraint()
    }
}

impl From<sqlx::Error> for DriverError {
    fn from(error: sqlx::Error) -> Self {
        Self(error)
    }
}

impl fmt::Display for DriverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_summary(&self.0, f)
    }
}

impl fmt::Debug for DriverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DriverError(")?;
        write_summary(&self.0, f)?;
        write!(f, ")")
    }
}

impl std::error::Error for DriverError {}

fn write_summary(error: &sqlx::Error, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    use sqlx::Error;
    match error {
        Error::Database(db) => {
            write!(
                f,
                "database error, SQLSTATE {}",
                db.code().as_deref().unwrap_or("unknown")
            )?;
            match db.constraint() {
                Some(constraint) => write!(f, ", constraint {constraint}"),
                None => Ok(()),
            }
        }
        Error::Io(io) => write!(f, "I/O error ({:?})", io.kind()),
        Error::Configuration(_) | Error::ConfigFile(_) => f.write_str("invalid configuration"),
        Error::Tls(_) => f.write_str("TLS error"),
        Error::Protocol(_) => f.write_str("protocol error"),
        Error::RowNotFound => f.write_str("no row returned"),
        Error::ColumnIndexOutOfBounds { index, len } => {
            write!(f, "column index {index} out of bounds ({len} columns)")
        }
        Error::ColumnNotFound(_) | Error::TypeNotFound { .. } => {
            f.write_str("column or type not found")
        }
        Error::ColumnDecode { .. } | Error::Decode(_) => f.write_str("cannot decode a value"),
        Error::Encode(_) => f.write_str("cannot encode a value"),
        Error::PoolTimedOut => f.write_str("timed out waiting for a pooled connection"),
        Error::PoolClosed => f.write_str("the pool is closed"),
        Error::WorkerCrashed => f.write_str("the connection worker crashed"),
        Error::Migrate(migrate) => write_migrate_summary(migrate, f),
        _ => f.write_str("driver error"),
    }
}

/// A `MigrateError` printed without the driver detail of the statement that failed.
pub struct MigrationError(MigrateError);

impl MigrationError {
    /// The original error, for programmatic checks only: never print it.
    pub fn get(&self) -> &MigrateError {
        &self.0
    }
}

impl From<MigrateError> for MigrationError {
    fn from(error: MigrateError) -> Self {
        Self(error)
    }
}

impl fmt::Display for MigrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_migrate_summary(&self.0, f)
    }
}

impl fmt::Debug for MigrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MigrationError(")?;
        write_migrate_summary(&self.0, f)?;
        write!(f, ")")
    }
}

impl std::error::Error for MigrationError {}

fn write_migrate_summary(error: &MigrateError, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match error {
        MigrateError::Execute(inner) => {
            f.write_str("while migrating: ")?;
            write_summary(inner, f)
        }
        MigrateError::ExecuteMigration(inner, version) => {
            write!(f, "migration {version} failed: ")?;
            write_summary(inner, f)
        }
        MigrateError::Source(_) => f.write_str("cannot read the migrations"),
        // The other variants name versions only.
        other => write!(f, "{other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configuration_errors_do_not_print_their_message() {
        let error = DriverError::from(sqlx::Error::Configuration(
            "postgres://bosco:secret@db/bosco".into(),
        ));
        assert!(
            !format!("{error} {error:?}").contains("secret"),
            "{error:?}"
        );
    }

    #[test]
    fn migration_errors_do_not_print_their_source() {
        let error = MigrationError::from(MigrateError::Source("alice@example.com".into()));
        assert!(!format!("{error} {error:?}").contains("alice"), "{error:?}");
    }

    #[test]
    fn version_errors_keep_their_version() {
        let error = MigrationError::from(MigrateError::VersionMissing(7));
        assert!(format!("{error}").contains('7'), "{error:?}");
    }
}
