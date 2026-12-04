//! Module roles and schemas, case for case with `packages/db/test/modules.integration.test.ts`,
//! plus the derivation checked against the TypeScript one (both backends share an install).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::future::Future;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bosco_db::modules::{
    LOCK_WAIT, ModuleError, ModuleMigrations, ModuleSetup, is_module_set_up, module_role,
    set_up_modules,
};
use common::with_migrated_pool;
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, Connection, PgConnection, PgPool, Row};
use url::Url;

const FIXTURE_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    journal: include_str!(
        "../../../packages/db/test/fixtures/module-migrations/meta/_journal.json"
    ),
    files: &[(
        "0000_items",
        include_str!("../../../packages/db/test/fixtures/module-migrations/0000_items.sql"),
    )],
};

fn setup(name: &str) -> ModuleSetup {
    ModuleSetup {
        name: name.to_owned(),
        migrations: FIXTURE_MIGRATIONS,
    }
}

fn role_of(url: &str, name: &str) -> String {
    module_role(url, name).unwrap().role
}

/// Runs one statement on a new connection to `url`.
async fn query(url: &str, sql: &str) -> Result<Vec<PgRow>, sqlx::Error> {
    let mut conn = PgConnection::connect(url).await?;
    let rows = sqlx::raw_sql(AssertSqlSafe(sql.to_owned()))
        .fetch_all(&mut conn)
        .await;
    conn.close().await?;
    rows
}

/// Runs one statement as the module's own role, through the connection string the core derives.
async fn as_module(url: &str, name: &str, sql: &str) -> Result<Vec<PgRow>, sqlx::Error> {
    query(&module_role(url, name).unwrap().connection_string, sql).await
}

fn sqlstate(result: Result<Vec<PgRow>, sqlx::Error>) -> String {
    let error = result.expect_err("the statement should have been refused");
    error
        .as_database_error()
        .unwrap()
        .code()
        .unwrap()
        .into_owned()
}

/// The suite's `beforeAll`: a migrated database with the fixture module set up. Roles are
/// cluster-wide and outlive the database: the ones in `roles` are dropped afterwards.
async fn with_fixture<F, Fut>(body: F)
where
    F: FnOnce(PgPool, String, Arc<Mutex<Vec<String>>>) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    with_migrated_pool(|pool, url| async move {
        let roles = Arc::new(Mutex::new(vec![role_of(&url, "fixture")]));
        set_up_modules(&pool, &url, &[setup("fixture")], LOCK_WAIT)
            .await
            .unwrap();
        let outcome = tokio::spawn(body(pool, url.clone(), Arc::clone(&roles))).await;
        let roles = roles.lock().unwrap().clone();
        for role in roles {
            query(
                &url,
                &format!(r#"drop owned by "{role}"; drop role "{role}""#),
            )
            .await
            .unwrap();
        }
        if let Err(error) = outcome {
            std::panic::resume_unwind(error.into_panic());
        }
    })
    .await;
}

#[tokio::test]
async fn applies_the_module_migrations_in_the_module_schema_owned_by_the_module_role() {
    with_fixture(|_, url, _| async move {
        let owners = query(
            &url,
            "select tableowner::text from pg_tables
             where schemaname = 'module_fixture' and tablename = 'item'",
        )
        .await
        .unwrap();
        let owners: Vec<String> = owners.iter().map(|row| row.get(0)).collect();
        assert_eq!(owners, [role_of(&url, "fixture")]);
        as_module(&url, "fixture", "insert into item (label) values ('one')")
            .await
            .unwrap();
        let labels = as_module(&url, "fixture", "select label from item")
            .await
            .unwrap();
        let labels: Vec<String> = labels.iter().map(|row| row.get(0)).collect();
        assert_eq!(labels, ["one"]);
    })
    .await;
}

#[tokio::test]
async fn refuses_the_module_role_any_read_of_the_core_schema() {
    with_fixture(|_, url, _| async move {
        for sql in [
            "select * from core.person",
            "select * from core.account",
            // Drizzle's journal in the TypeScript case; a Rust-migrated database keeps sqlx's.
            "select * from public._sqlx_migrations",
            // The job queue: a module reaches its jobs only through the core contract.
            "select * from bosco_jobs.job",
            "select * from bosco_jobs.schedule",
            "insert into bosco_jobs.job (queue, kind, name, max_attempts)
             values ('bosco-module.fixture', 'job', 'record', 4)",
        ] {
            assert_eq!(
                sqlstate(as_module(&url, "fixture", sql).await),
                "42501",
                "{sql}"
            );
        }
    })
    .await;
}

#[tokio::test]
async fn gives_the_module_role_no_way_to_grow_its_own_rights() {
    with_fixture(|_, url, _| async move {
        for sql in ["create schema other", "set role bosco"] {
            assert_eq!(
                sqlstate(as_module(&url, "fixture", sql).await),
                "42501",
                "{sql}"
            );
        }
        let role = role_of(&url, "fixture");
        let rows = query(
            &url,
            &format!(
                "select rolsuper, rolcreaterole, rolcreatedb, rolinherit, rolreplication,
                 rolbypassrls from pg_roles where rolname = '{role}'"
            ),
        )
        .await
        .unwrap();
        let row = rows.first().expect("the role exists");
        let attributes: Vec<bool> = (0..6).map(|index| row.get(index)).collect();
        assert_eq!(attributes, [false; 6]);
    })
    .await;
}

#[tokio::test]
async fn stores_no_plain_text_password_for_the_role() {
    with_fixture(|_, url, _| async move {
        let role = role_of(&url, "fixture");
        let rows = query(
            &url,
            &format!(
                "select rolpassword like 'SCRAM-SHA-256$%' from pg_authid where rolname = '{role}'"
            ),
        )
        .await
        .unwrap();
        let scram: Vec<bool> = rows.iter().map(|row| row.get(0)).collect();
        assert_eq!(scram, [true]);
    })
    .await;
}

#[tokio::test]
async fn is_safe_to_rerun_each_migration_is_applied_once_and_the_rows_stay() {
    with_fixture(|pool, url, _| async move {
        as_module(&url, "fixture", "insert into item (label) values ('one')")
            .await
            .unwrap();
        set_up_modules(&pool, &url, &[setup("fixture")], LOCK_WAIT)
            .await
            .unwrap();
        for table in ["__bosco_migrations", "item"] {
            let rows = as_module(&url, "fixture", &format!("select count(*) from {table}"))
                .await
                .unwrap();
            let count: i64 = rows.first().unwrap().get(0);
            assert_eq!(count, 1, "{table}");
        }
    })
    .await;
}

#[tokio::test]
async fn re_asserts_the_narrow_role_attributes_on_every_start() {
    with_fixture(|pool, url, _| async move {
        let role = role_of(&url, "fixture");
        query(&url, &format!(r#"alter role "{role}" inherit createrole"#))
            .await
            .unwrap();
        set_up_modules(&pool, &url, &[setup("fixture")], LOCK_WAIT)
            .await
            .unwrap();
        let rows = query(
            &url,
            &format!("select rolinherit, rolcreaterole from pg_roles where rolname = '{role}'"),
        )
        .await
        .unwrap();
        let row = rows.first().unwrap();
        assert_eq!(
            (row.get::<bool, _>(0), row.get::<bool, _>(1)),
            (false, false)
        );
    })
    .await;
}

#[tokio::test]
async fn refuses_to_start_on_a_module_role_someone_widened_beyond_what_it_may_reset() {
    with_fixture(|pool, url, _| async move {
        let role = role_of(&url, "fixture");
        query(&url, &format!(r#"alter role "{role}" createdb"#))
            .await
            .unwrap();
        let refused = set_up_modules(&pool, &url, &[setup("fixture")], LOCK_WAIT).await;
        assert!(
            matches!(&refused, Err(ModuleError::RoleWidened(widened)) if *widened == role),
            "{refused:?}"
        );
        assert!(refused.unwrap_err().to_string().contains("createdb"));
    })
    .await;
}

#[tokio::test]
async fn gives_up_waiting_for_another_instance_holding_the_lock_after_the_lock_timeout() {
    with_fixture(|pool, url, _| async move {
        let mut holder = PgConnection::connect(&url).await.unwrap();
        sqlx::query("select pg_advisory_lock(hashtext('bosco.modules'))")
            .execute(&mut holder)
            .await
            .unwrap();
        let refused =
            set_up_modules(&pool, &url, &[setup("fixture")], Duration::from_millis(200)).await;
        holder.close().await.unwrap();
        assert!(
            matches!(refused, Err(ModuleError::LockTimeout)),
            "{refused:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn works_for_an_app_user_with_createrole_and_create_on_the_database_only() {
    with_fixture(|_, url, roles| async move {
        // The database tag of the fixture role: unique per test database.
        let app_user = format!("bosco_app_{}", &role_of(&url, "fixture")[8..16]);
        let mut app_url = Url::parse(&url).unwrap();
        let database = app_url.path().trim_start_matches('/').to_owned();
        app_url.set_username(&app_user).unwrap();
        app_url.set_password(Some("app-secret")).unwrap();
        let app_url = app_url.to_string();
        roles
            .lock()
            .unwrap()
            .extend([role_of(&app_url, "second"), app_user.clone()]);
        query(
            &url,
            &format!(r#"create role "{app_user}" login createrole password 'app-secret'"#),
        )
        .await
        .unwrap();
        query(
            &url,
            &format!(r#"grant create on database "{database}" to "{app_user}""#),
        )
        .await
        .unwrap();
        let app_pool = bosco_db::connect(&app_url).await.unwrap();
        let outcome = set_up_modules(&app_pool, &app_url, &[setup("second")], LOCK_WAIT).await;
        app_pool.close().await;
        outcome.unwrap();
        let rows = as_module(&app_url, "second", "select count(*) from item")
            .await
            .unwrap();
        assert_eq!(rows.first().unwrap().get::<i64, _>(0), 0);
    })
    .await;
}

#[tokio::test]
async fn says_whether_a_module_is_set_up() {
    with_fixture(|pool, url, _| async move {
        let fixture = module_role(&url, "fixture").unwrap();
        let never = module_role(&url, "never-enabled").unwrap();
        assert!(is_module_set_up(&pool, &fixture).await.unwrap());
        assert!(!is_module_set_up(&pool, &never).await.unwrap());
    })
    .await;
}

// --- module_role ---

#[test]
fn derives_a_role_per_database_and_module_and_a_password_the_url_alone_does_not_give() {
    let a = module_role("postgres://app:secret@host:5432/one", "notes").unwrap();
    let b = module_role("postgres://app:secret@host:5432/two", "notes").unwrap();
    let c = module_role("postgres://app:other@host:5432/one", "notes").unwrap();
    let suffix = a.role.strip_prefix("bosco_m_").unwrap();
    let (tag, name) = suffix.split_once('_').unwrap();
    assert!(
        tag.len() == 8 && tag.chars().all(|c| c.is_ascii_hexdigit()),
        "{}",
        a.role
    );
    assert_eq!(name, "notes");
    assert_ne!(a.role, b.role);
    assert_eq!(a.schema, "module_notes");
    let url = Url::parse(&a.connection_string).unwrap();
    let password = url.password().unwrap();
    assert!(password.len() == 64 && password.chars().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(
        Url::parse(&c.connection_string)
            .unwrap()
            .password()
            .unwrap(),
        password
    );
    assert_eq!(url.username(), a.role);
}

#[test]
fn refuses_an_app_connection_string_without_a_password() {
    let refused = module_role("postgres://app@host:5432/db", "notes");
    assert!(
        matches!(refused, Err(ModuleError::MissingPassword)),
        "{refused:?}"
    );
}

#[test]
fn maps_hyphens_to_underscores_and_refuses_a_malformed_name() {
    let role = module_role("postgres://app:s@h/db", "example-notes").unwrap();
    assert_eq!(role.schema, "module_example_notes");
    let long = "x".repeat(41);
    for name in ["", "Notes", "1notes", "a_b", "a--b", "a-", long.as_str()] {
        let refused = module_role("postgres://app:s@h/db", name);
        assert!(
            matches!(refused, Err(ModuleError::InvalidName(_))),
            "{name:?}"
        );
    }
}

#[test]
fn derives_the_same_role_and_connection_string_as_nest() {
    const SCRIPT: &str = r#"
import { moduleRole } from './src/modules.ts';
const urls = JSON.parse(process.env.URLS);
console.log(JSON.stringify(urls.map(([url, name]) => moduleRole(url, name))));
"#;
    let cases = [
        ("postgres://app:secret@host:5432/one", "notes"),
        (
            "postgres://app:s%40cr%2Ft@host/bosco?sslmode=disable",
            "example-notes",
        ),
        ("postgres://app:secret@host:5432", "career"),
    ];
    let urls = serde_json::to_string(&cases).unwrap();
    let output = Command::new("pnpm")
        .args(["--filter", "@bosco/db", "exec", "tsx", "-e", SCRIPT])
        .current_dir(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .env("URLS", urls)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let nest: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout).unwrap();
    for ((url, name), expected) in cases.iter().zip(nest) {
        let role = module_role(url, name).unwrap();
        assert_eq!(expected["role"], role.role.as_str(), "{name}");
        assert_eq!(expected["schema"], role.schema.as_str(), "{name}");
        assert_eq!(
            expected["connectionString"],
            role.connection_string.as_str(),
            "{name}"
        );
    }
}
