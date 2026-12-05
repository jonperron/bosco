//! Module roles and schemas (port of `packages/db/src/modules.ts`, lot 7): each module gets its
//! own Postgres role and schema, derived the same way as the removed Nest API did.

use std::fmt;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use sqlx::postgres::PgPoolOptions;
use sqlx::{AssertSqlSafe, Connection, PgConnection, PgExecutor, PgPool};
use url::Url;

use crate::DriverError;
use crate::migrate::{LOCK_NOT_AVAILABLE, sha256_hex};

// 40 characters keep the role name under Postgres' 63 bytes.
const MAX_NAME_LENGTH: usize = 40;
const SCRAM_ITERATIONS: u32 = 4096;
/// The default wait on the `bosco.modules` lock: a hung instance fails the others' startup
/// loudly instead of blocking it forever (as in Nest).
pub const LOCK_WAIT: Duration = Duration::from_secs(120);
const MIGRATION_TIMEOUT: &str = "120000ms";
const ROLE_ATTRIBUTES: &str =
    "login noinherit nosuperuser nocreatedb nocreaterole noreplication nobypassrls";
// Re-asserted on every start. A CREATEROLE app user may not touch the others, so they are checked.
const ROLE_RESET: &str = "login noinherit nocreaterole";

/// What can go wrong deriving a module's role or setting modules up.
#[derive(Debug, thiserror::Error)]
pub enum ModuleError {
    #[error(
        "invalid module name {0:?}: lowercase letters and digits in words joined by single \
         hyphens, starting with a letter, at most 40 characters"
    )]
    InvalidName(String),
    /// Without it the HMAC key would be empty, and anyone could compute every module's password.
    #[error("DATABASE_URL must carry the password of its user when modules are enabled")]
    MissingPassword,
    /// The app connection string is not a URL (its text is not printed: it holds a password).
    #[error("DATABASE_URL is not a valid URL")]
    InvalidUrl,
    #[error("module role {0} has superuser, createdb, replication or bypassrls: remove them")]
    RoleWidened(String),
    /// Another instance held the `bosco.modules` lock past the wait limit.
    #[error("another instance held the module setup lock too long; is one stuck?")]
    LockTimeout,
    #[error("cannot read the migrations of module {module}: {reason}")]
    Migrations { module: String, reason: String },
    #[error("cannot derive the credentials of a module role")]
    KeyDerivation,
    #[error("database query failed: {0}")]
    Query(#[from] DriverError),
}

impl From<sqlx::Error> for ModuleError {
    fn from(error: sqlx::Error) -> Self {
        Self::Query(error.into())
    }
}

/// A module's Drizzle migrations, embedded in the binary at build time (`include_str!`), so an
/// image needs no source tree: the `meta/_journal.json` text and each `(tag, sql)` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleMigrations {
    pub journal: &'static str,
    pub files: &'static [(&'static str, &'static str)],
}

impl ModuleMigrations {
    /// No migration: a module without tables (tests).
    pub const NONE: Self = Self {
        journal: r#"{"entries":[]}"#,
        files: &[],
    };
}

/// What the core needs to set a module up: its name and its Drizzle migrations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleSetup {
    pub name: String,
    pub migrations: ModuleMigrations,
}

/// The Postgres identity of a module: its own role, its own schema, and how to connect as it.
/// Debug leaves the connection string out: it carries the role's password.
#[derive(Clone, PartialEq, Eq)]
pub struct ModuleRole {
    pub role: String,
    pub schema: String,
    pub connection_string: String,
}

impl fmt::Debug for ModuleRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModuleRole")
            .field("role", &self.role)
            .field("schema", &self.schema)
            .finish_non_exhaustive()
    }
}

/// Lowercase words of letters and digits joined by single hyphens, starting with a letter, at
/// most 40 characters.
pub fn is_module_name(name: &str) -> bool {
    name.len() <= MAX_NAME_LENGTH
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.split('-').all(|word| {
            !word.is_empty()
                && word
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}

fn hmac(key: &[u8], message: &[u8]) -> Result<[u8; 32], ModuleError> {
    // HMAC takes a key of any length: this error is never expected.
    let mut mac =
        <Hmac<Sha256> as KeyInit>::new_from_slice(key).map_err(|_| ModuleError::KeyDerivation)?;
    mac.update(message);
    Ok(mac.finalize().into_bytes().into())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Percent-decoded like `decodeURIComponent`: bytes that are not UTF-8 are refused, not replaced.
fn decoded(text: &str) -> Result<String, ModuleError> {
    percent_encoding::percent_decode_str(text)
        .decode_utf8()
        .map(|text| text.into_owned())
        .map_err(|_| ModuleError::InvalidUrl)
}

/// Derives the module's role and credentials from the app's connection string. The role name
/// carries a hash of the database name, as roles are shared by every database of the cluster.
/// The password is an HMAC keyed by the app user's password: stable across restarts and
/// instances, and unknown to anyone who does not already hold the app's own credentials.
pub fn module_role(app_connection_string: &str, name: &str) -> Result<ModuleRole, ModuleError> {
    if !is_module_name(name) {
        return Err(ModuleError::InvalidName(name.to_owned()));
    }
    let mut url = Url::parse(app_connection_string).map_err(|_| ModuleError::InvalidUrl)?;
    let app_user = decoded(url.username())?;
    let app_password = decoded(url.password().unwrap_or(""))?;
    if app_password.is_empty() {
        return Err(ModuleError::MissingPassword);
    }
    // libpq connects to the database named after the user when the URL names none.
    let path = url.path();
    let database = match decoded(path.strip_prefix('/').unwrap_or(path))? {
        named if !named.is_empty() => named,
        _ => app_user,
    };
    let suffix = name.replace('-', "_");
    let database_tag: String = sha256_hex(&database).chars().take(8).collect();
    let role = format!("bosco_m_{database_tag}_{suffix}");
    let password = hex(&hmac(
        app_password.as_bytes(),
        format!("bosco-module-role:{database}:{name}").as_bytes(),
    )?);
    url.set_username(&role)
        .and_then(|()| url.set_password(Some(&password)))
        .map_err(|()| ModuleError::InvalidUrl)?;
    Ok(ModuleRole {
        role,
        schema: format!("module_{suffix}"),
        connection_string: url.into(),
    })
}

/// PBKDF2-HMAC-SHA256 with a 32-byte output: one block (RFC 8018, section 5.2).
fn pbkdf2_sha256(password: &[u8], salt: &[u8], iterations: u32) -> Result<[u8; 32], ModuleError> {
    let mut block = salt.to_vec();
    block.extend_from_slice(&1_u32.to_be_bytes());
    let mut previous = hmac(password, &block)?;
    let mut output = previous;
    for _ in 1..iterations {
        previous = hmac(password, &previous)?;
        output
            .iter_mut()
            .zip(previous)
            .for_each(|(out, byte)| *out ^= byte);
    }
    Ok(output)
}

/// The SCRAM-SHA-256 verifier of the password (RFC 5802, Postgres' stored format). Sending it
/// in place of the password keeps the plain password out of any server log of the statement.
/// The salt is derived too, so a rerun stores the same verifier.
fn scram_verifier(password: &str) -> Result<String, ModuleError> {
    let salt = hmac(password.as_bytes(), b"bosco-module-role-salt")?;
    let salt = salt.get(..16).unwrap_or(&salt);
    let salted = pbkdf2_sha256(password.as_bytes(), salt, SCRAM_ITERATIONS)?;
    let client_key = hmac(&salted, b"Client Key")?;
    let server_key = hmac(&salted, b"Server Key")?;
    let stored = Sha256::digest(client_key);
    Ok(format!(
        "SCRAM-SHA-256${SCRAM_ITERATIONS}:{}${}:{}",
        BASE64.encode(salt),
        BASE64.encode(stored),
        BASE64.encode(server_key)
    ))
}

/// Whether the module's role and schema exist: false for a module never enabled on this install.
pub async fn is_module_set_up(
    executor: impl PgExecutor<'_>,
    role: &ModuleRole,
) -> Result<bool, DriverError> {
    Ok(sqlx::query_scalar!(
        r#"select exists (select 1 from pg_roles r join pg_namespace n on n.nspname = $1
           where r.rolname = $2) as "set_up!""#,
        role.schema,
        role.role,
    )
    .fetch_one(executor)
    .await?)
}

/// Creates or refreshes each module's role and schema, then applies its pending migrations as
/// that role. Needs an app user with CREATEROLE and CREATE on the database. Instances starting
/// together queue on the `bosco.modules` advisory lock (the key the removed Nest API took),
/// waiting at most `lock_wait` ([`LOCK_WAIT`] in production). Never drops anything: a disabled
/// module keeps its data.
pub async fn set_up_modules(
    pool: &PgPool,
    app_connection_string: &str,
    modules: &[ModuleSetup],
    lock_wait: Duration,
) -> Result<(), ModuleError> {
    if modules.is_empty() {
        return Ok(());
    }
    // A session lock belongs to one connection: the whole run uses this one, off the pool.
    let mut conn = pool.acquire().await?.detach();
    sqlx::query!(
        "select set_config('lock_timeout', $1, false)",
        format!("{}ms", lock_wait.as_millis().max(1)), // 0 would mean no limit
    )
    .fetch_one(&mut conn)
    .await?;
    sqlx::query!("select pg_advisory_lock(hashtext('bosco.modules'))")
        .execute(&mut conn)
        .await
        .map_err(
            |error| match error.as_database_error().and_then(|db| db.code()) {
                Some(code) if code == LOCK_NOT_AVAILABLE => ModuleError::LockTimeout,
                _ => ModuleError::from(error),
            },
        )?;
    for module in modules {
        let identity = module_role(app_connection_string, &module.name)?;
        let migrations = read_migrations(&module.name, module.migrations)?;
        provision_role(&mut conn, &identity).await?;
        migrate_module(&identity, &migrations).await?;
    }
    // Closing the connection releases the lock; on an error above, dropping it does too.
    conn.close().await?;
    Ok(())
}

async fn provision_role(conn: &mut PgConnection, identity: &ModuleRole) -> Result<(), ModuleError> {
    // The role and schema names are made of the validated module name and hex digits only, so
    // quoting them is enough; DDL takes no bind parameters.
    let ModuleRole { role, schema, .. } = identity;
    let widened = sqlx::query_scalar!(
        r#"select (rolsuper or rolcreatedb or rolreplication or rolbypassrls) as "widened!"
           from pg_roles where rolname = $1"#,
        role,
    )
    .fetch_optional(&mut *conn)
    .await?;
    match widened {
        None => ddl(conn, format!(r#"create role "{role}" {ROLE_ATTRIBUTES}"#)).await?,
        Some(true) => return Err(ModuleError::RoleWidened(role.clone())),
        Some(false) => {}
    }
    ddl(conn, format!(r#"alter role "{role}" {ROLE_RESET}"#)).await?;
    let url = Url::parse(&identity.connection_string).map_err(|_| ModuleError::InvalidUrl)?;
    let password = decoded(url.password().unwrap_or(""))?;
    // The verifier is base64, digits, ':' and '$' only, never a quote.
    let verifier = scram_verifier(&password)?;
    ddl(
        conn,
        format!(r#"alter role "{role}" password '{verifier}'"#),
    )
    .await?;
    // Unqualified names in the module's migrations and queries land in its own schema.
    ddl(
        conn,
        format!(r#"alter role "{role}" set search_path = "{schema}""#),
    )
    .await?;
    ddl(conn, format!(r#"create schema if not exists "{schema}""#)).await?;
    ddl(
        conn,
        format!(r#"grant usage, create on schema "{schema}" to "{role}""#),
    )
    .await?;
    Ok(())
}

async fn ddl(conn: &mut PgConnection, statement: String) -> Result<(), sqlx::Error> {
    sqlx::raw_sql(AssertSqlSafe(statement))
        .execute(conn)
        .await
        .map(|_| ())
}

/// One migration of a module, as Drizzle's `readMigrationFiles` gives it.
struct ModuleMigration {
    statements: Vec<String>,
    folder_millis: i64,
    hash: String,
}

/// Reads `meta/_journal.json` and each `<tag>.sql` it lists, in journal order: the statements
/// split on `--> statement-breakpoint`, the journal's `when`, the sha256 of the file.
fn read_migrations(
    module: &str,
    migrations: ModuleMigrations,
) -> Result<Vec<ModuleMigration>, ModuleError> {
    let failure = |reason: &str| ModuleError::Migrations {
        module: module.to_owned(),
        reason: reason.to_owned(),
    };
    let journal: serde_json::Value = serde_json::from_str(migrations.journal)
        .map_err(|_| failure("meta/_journal.json is not JSON"))?;
    let entries = journal
        .get("entries")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| failure("meta/_journal.json has no entries"))?;
    entries
        .iter()
        .map(|entry| {
            let tag = entry
                .get("tag")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| failure("a journal entry has no tag"))?;
            let folder_millis = entry
                .get("when")
                .and_then(serde_json::Value::as_i64)
                .ok_or_else(|| failure("a journal entry has no when"))?;
            let sql = migrations
                .files
                .iter()
                .find_map(|(file, sql)| (*file == tag).then_some(*sql))
                .ok_or_else(|| failure("a migration file of the journal is missing"))?;
            Ok(ModuleMigration {
                statements: sql
                    .split("--> statement-breakpoint")
                    .map(str::to_owned)
                    .collect(),
                folder_millis,
                hash: sha256_hex(sql),
            })
        })
        .collect()
}

/// Drizzle's own migrator starts with CREATE SCHEMA IF NOT EXISTS, which needs CREATE on the
/// database even when the schema exists; the module role must not hold it. Same journal logic
/// as Nest's: `__bosco_migrations` in the module schema, by `created_at` (the journal's `when`).
async fn migrate_module(
    identity: &ModuleRole,
    migrations: &[ModuleMigration],
) -> Result<(), ModuleError> {
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&identity.connection_string)
        .await?;
    let outcome = apply_module_migrations(&pool, migrations).await;
    pool.close().await;
    outcome
}

async fn apply_module_migrations(
    pool: &PgPool,
    migrations: &[ModuleMigration],
) -> Result<(), ModuleError> {
    // Runtime queries: the module schema is not part of the schema `query!` is checked against.
    sqlx::raw_sql(
        "create table if not exists __bosco_migrations (
         id serial primary key, hash text not null, created_at bigint not null)",
    )
    .execute(pool)
    .await?;
    let mut tx = pool.begin().await?;
    sqlx::query("select set_config('statement_timeout', $1, true)")
        .bind(MIGRATION_TIMEOUT)
        .execute(&mut *tx)
        .await?;
    let last: Option<i64> = sqlx::query_scalar(
        "select created_at from __bosco_migrations order by created_at desc limit 1",
    )
    .fetch_optional(&mut *tx)
    .await?;
    let last = last.unwrap_or(-1);
    for migration in migrations.iter().filter(|m| m.folder_millis > last) {
        for statement in &migration.statements {
            sqlx::raw_sql(AssertSqlSafe(statement.as_str()))
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("insert into __bosco_migrations (hash, created_at) values ($1, $2)")
            .bind(&migration.hash)
            .bind(migration.folder_millis)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pbkdf2_matches_the_rfc_7914_vector() {
        let derived = pbkdf2_sha256(b"passwd", b"salt", 1).unwrap();
        assert_eq!(
            hex(&derived),
            "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc"
        );
    }

    #[test]
    fn pbkdf2_matches_the_published_4096_iteration_vector() {
        let derived = pbkdf2_sha256(b"password", b"salt", 4096).unwrap();
        assert_eq!(
            hex(&derived),
            "c5e478d59288c841aa530db6845c4c8d962893a001ce4e11a4963873aa98134a"
        );
    }

    #[test]
    fn refuses_a_password_that_is_not_utf8_once_decoded() {
        let refused = module_role("postgres://app:%ff@host/db", "notes");
        assert!(
            matches!(refused, Err(ModuleError::InvalidUrl)),
            "{refused:?}"
        );
    }

    #[test]
    fn scram_verifier_has_the_postgres_shape_and_is_stable() {
        let verifier = scram_verifier("secret").unwrap();
        assert!(verifier.starts_with("SCRAM-SHA-256$4096:"), "{verifier}");
        assert!(!verifier.contains('\''), "{verifier}");
        assert_eq!(verifier, scram_verifier("secret").unwrap());
    }

    #[test]
    fn module_role_debug_hides_the_password() {
        let role = module_role("postgres://app:secret@host/db", "notes").unwrap();
        let password = Url::parse(&role.connection_string)
            .unwrap()
            .password()
            .unwrap()
            .to_owned();
        assert!(!format!("{role:?}").contains(&password), "{role:?}");
    }
}
