//! Career in the image (ports `career-module` and `career-migration-upgrade` integration tests):
//! registered and named by `BOSCO_MODULES=career`, given its own schema and role once enabled,
//! refused the core schema by Postgres, and every embedded migration applied to an install that
//! ran only the older ones.

use bosco_api::modules::{REGISTERED_MODULES, resolve_enabled_modules};
use bosco_contract::{Module, ModuleManifest, ModuleMigrations, PgPool};
use bosco_module_career::CAREER;
use serde_json::Value;

use crate::common::with_migrated_database;

/// Career as an install that ran its migrations up to, and without, `missing`.
struct Before(&'static ModuleManifest);

impl Module for Before {
    fn manifest(&self) -> &'static ModuleManifest {
        self.0
    }
}

fn before(missing: &str) -> Before {
    let career = CAREER.manifest();
    let mut journal: Value = serde_json::from_str(career.migrations.journal).unwrap();
    let entries = journal["entries"].as_array_mut().unwrap();
    let cut = entries
        .iter()
        .position(|entry| entry["tag"] == missing)
        .unwrap();
    entries.truncate(cut);
    let journal: &'static str = Box::leak(journal.to_string().into_boxed_str());
    Before(Box::leak(Box::new(ModuleManifest {
        migrations: ModuleMigrations {
            journal,
            files: career.migrations.files,
        },
        ..*career
    })))
}

async fn tables(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar(
        "select table_name::text from information_schema.tables \
         where table_schema = 'module_career' order by 1",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

/// The career columns named `edited_by` that are still NOT NULL (0003 drops the constraint).
async fn required_editors(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar(
        "select table_name::text from information_schema.columns \
         where table_schema = 'module_career' and column_name = 'edited_by' \
         and is_nullable = 'NO' order by 1",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn set_up(pool: &PgPool, url: &str, module: &'static dyn Module) {
    bosco_core::set_up_modules(pool, url, &[module], &[module])
        .await
        .unwrap();
}

#[test]
fn module_career_is_registered_and_named_by_bosco_modules() {
    let enabled = resolve_enabled_modules(REGISTERED_MODULES, &["career".to_owned()]).unwrap();
    let names: Vec<&str> = enabled.iter().map(|m| m.manifest().name).collect();
    assert_eq!(names, ["career"], "enabled");
    assert!(
        resolve_enabled_modules(REGISTERED_MODULES, &["careers".to_owned()]).is_err(),
        "an unknown name stops the application"
    );
}

#[tokio::test]
async fn module_career_disabled_mounts_nothing_and_creates_nothing() {
    with_migrated_database(|pool, url| async move {
        bosco_core::set_up_modules(&pool, &url, REGISTERED_MODULES, &[])
            .await
            .unwrap();
        assert_eq!(
            tables(&pool).await,
            Vec::<String>::new(),
            "no career schema"
        );
        let schema: bool = sqlx::query_scalar(
            "select exists (select 1 from pg_namespace where nspname = 'module_career')",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        // Its routes answer 404 while disabled: rights.rs, one_on_ones.rs and paths.rs check it.
        assert!(!schema, "no career schema");
    })
    .await;
}

#[tokio::test]
async fn module_career_enabled_gets_its_schema_and_role_refused_the_core() {
    with_migrated_database(|pool, url| async move {
        set_up(&pool, &url, &CAREER).await;
        let db = bosco_core::module_database(&url, &CAREER).unwrap();
        let mut role = db.pool().acquire().await.unwrap();
        let search_path: String = sqlx::query_scalar("show search_path")
            .fetch_one(&mut *role)
            .await
            .unwrap();
        assert_eq!(search_path, "module_career", "search path");
        for sql in [
            "select * from core.person",
            "create table core.intruder (id int)",
        ] {
            let error = sqlx::query(sql).execute(&mut *role).await.unwrap_err();
            let code = error.as_database_error().unwrap().code().unwrap();
            assert_eq!(code, "42501", "{sql}");
        }
        drop(role);
        db.pool().close().await;
    })
    .await;
}

#[tokio::test]
async fn module_career_upgrade_adds_the_tables_of_every_later_migration() {
    for (missing, absent, added) in [
        (
            "0002_one_on_ones",
            "one_on_one",
            &[
                "one_on_one",
                "objective",
                "objective_key_result",
                "objective_one_on_one",
            ][..],
        ),
        (
            "0004_objectives",
            "objective",
            &["objective", "training_item"][..],
        ),
        (
            "0005_training_plan",
            "training_item",
            &[
                "career_placement",
                "assessment",
                "skill_to_grow",
                "training_item",
                "team_budget",
            ][..],
        ),
    ] {
        let module: &'static Before = Box::leak(Box::new(before(missing)));
        with_migrated_database(move |pool, url| async move {
            set_up(&pool, &url, module).await;
            let old = tables(&pool).await;
            assert!(old.contains(&"career_path".to_owned()), "{missing}: paths");
            assert!(
                !old.contains(&absent.to_owned()),
                "{missing}: {absent} not yet"
            );
            let before_0003 = missing < "0003";
            assert_eq!(
                required_editors(&pool).await.len(),
                if before_0003 { 4 } else { 0 },
                "{missing}: edited_by required before 0003 only"
            );
            set_up(&pool, &url, &CAREER).await;
            assert_eq!(
                required_editors(&pool).await,
                Vec::<String>::new(),
                "{missing}: 0003 applied on upgrade"
            );
            let new = tables(&pool).await;
            for table in added {
                assert!(
                    new.contains(&(*table).to_owned()),
                    "{missing}: {table} added"
                );
            }
        })
        .await;
    }
}
