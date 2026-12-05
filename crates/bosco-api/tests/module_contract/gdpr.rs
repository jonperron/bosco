//! The fixture's GDPR hooks through the core (Nest's `person-export` and `retention`
//! integration tests): the export holds only what the manager can open and fails on a format it
//! cannot read; the retention purge runs a module's purge hook with its cutoff, as its role, and
//! counts a failing module in the erasure and in its purge.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::http::{Method, StatusCode};
use bosco_contract::{
    ErasureModules, Module, ModuleDatabase, ModuleError, ModuleFuture, ModuleManifest,
    ModuleServices, PersonId, RightsService,
};
use bosco_core::{
    MasterKey, ModuleRetention, RetentionFailed, RetentionService, RetentionSettings,
};
use bosco_module_fixture::{FIXTURE, MANIFEST};
use serde_json::json;
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::{BASE, Install, MASTER_KEY, call, with_install};

fn master_key() -> Option<MasterKey> {
    Some(MasterKey::from_bytes(&MASTER_KEY).unwrap())
}

async fn add_note(install: &Install, app: &axum::Router, text: &str) {
    let (status, _) = call(
        app,
        Method::POST,
        "/api/manager-key",
        &install.current,
        None,
    )
    .await;
    assert!(
        status.is_success() || status == StatusCode::CONFLICT,
        "key: {status}"
    );
    let notes = format!("{BASE}/notes/{}", install.target);
    let body = Some(json!({ "text": text }));
    let (status, _) = call(app, Method::POST, &notes, &install.current, body).await;
    assert_eq!(status, StatusCode::CREATED, "note added");
}

#[tokio::test]
async fn the_export_holds_the_notes_the_manager_can_read_and_omits_the_others_entirely() {
    with_install(|install| async move {
        let app = install.app(true);
        // A note the previous manager wrote, sealed for the fixture through their contract: the
        // current manager cannot open it.
        let (status, _) = call(
            &app,
            Method::POST,
            "/api/manager-key",
            &install.previous,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "previous key");
        let rights = RightsService::new(install.pool.clone(), false);
        let previous = rights.manager_for_session(&install.previous).await.unwrap();
        let keys = Arc::new(bosco_core::manager_keys(install.pool.clone(), master_key()));
        let services = Arc::new(ModuleServices::new(
            install.pool.clone(),
            keys,
            rights,
            "EUR".into(),
        ));
        let secret = "previous manager secret";
        let sealed = services
            .contract(&MANIFEST, previous)
            .encrypt(secret.as_bytes(), "note:previous")
            .await
            .unwrap();
        sqlx::query("insert into note (person_id, purpose, ciphertext) values ($1::uuid, $2, $3)")
            .bind(&install.target)
            .bind("note:previous")
            .bind(&sealed)
            .execute(install.module_pool())
            .await
            .unwrap();
        add_note(&install, &app, "current manager note").await;

        let export = format!("/api/people/{}/export", install.target);
        let (status, body) = call(&app, Method::GET, &export, &install.current, None).await;
        assert_eq!(status, StatusCode::OK, "export");
        assert_eq!(
            body["modules"],
            json!({ "fixture": { "notes": ["current manager note"] } }),
            "only the readable note"
        );
        let text = body.to_string();
        assert!(!text.contains(secret), "no secret");
        assert!(!text.contains("note:previous"), "no purpose");
    })
    .await;
}

#[tokio::test]
async fn the_export_fails_rather_than_omit_a_note_in_a_format_this_code_cannot_read() {
    with_install(|install| async move {
        let app = install.app(true);
        add_note(&install, &app, "current manager note").await;
        // A version byte from a later release, as after a rollback past a format change.
        sqlx::query("update note set ciphertext = set_byte(ciphertext, 0, 255)")
            .execute(install.module_pool())
            .await
            .unwrap();
        let export = format!("/api/people/{}/export", install.target);
        let (status, _) = call(&app, Method::GET, &export, &install.current, None).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "export fails");
        let exports: i64 =
            sqlx::query_scalar("select count(*) from core.audit_log where action = 'export'")
                .fetch_one(&install.pool)
                .await
                .unwrap();
        assert_eq!(exports, 0, "no export entry");
    })
    .await;
}

/// The fixture with a purge hook (Nest's `purgingFixture`): it records its cutoff, runs one
/// statement as the module's role and answers 3; `FAIL` makes its erase and purge fail.
struct Purging(&'static ModuleManifest);

static PURGING_MANIFEST: ModuleManifest = ModuleManifest {
    purge: true,
    ..MANIFEST
};
static PURGING: Purging = Purging(&PURGING_MANIFEST);
/// Never set up on the install: its purge must not run.
static UNSET_MANIFEST: ModuleManifest = ModuleManifest {
    name: "never-set-up",
    purge: true,
    ..MANIFEST
};
static UNSET: Purging = Purging(&UNSET_MANIFEST);
static FAIL: AtomicBool = AtomicBool::new(false);
static CUTOFFS: Mutex<Vec<(&str, OffsetDateTime)>> = Mutex::new(Vec::new());

impl Module for Purging {
    fn manifest(&self) -> &'static ModuleManifest {
        self.0
    }

    fn erase<'a>(
        &'a self,
        person: PersonId,
        connection: &'a mut PgConnection,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async move {
            if FAIL.load(Ordering::SeqCst) {
                return Err(ModuleError::Other("simulated erase failure".into()));
            }
            FIXTURE.erase(person, connection).await
        })
    }

    fn purge<'a>(
        &'a self,
        older_than: OffsetDateTime,
        db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<u64, ModuleError>> {
        Box::pin(async move {
            if FAIL.load(Ordering::SeqCst) {
                return Err(ModuleError::Other("simulated purge failure".into()));
            }
            CUTOFFS.lock().unwrap().push((self.0.name, older_than));
            let role: String = sqlx::query_scalar("select current_user::text")
                .fetch_one(db.pool())
                .await?;
            assert!(
                role.starts_with("bosco_m_") && role.ends_with("_fixture"),
                "runs as the module role: {role}"
            );
            let bound: String = sqlx::query_scalar("show statement_timeout")
                .fetch_one(db.pool())
                .await?;
            assert_eq!(bound, "1min", "each statement bounded");
            Ok(3)
        })
    }
}

/// The `purge` audit entries: (module, purpose), sorted.
async fn purge_entries(install: &Install) -> Vec<(Option<String>, String)> {
    let mut entries: Vec<(Option<String>, String)> = sqlx::query_as(
        "select module, purpose from core.audit_log where action = 'purge' \
         and actor_person_id is null and subject_person_id is null",
    )
    .fetch_all(&install.pool)
    .await
    .unwrap();
    entries.sort();
    entries
}

/// A person `current` managed until 31 days ago, with a fixture note.
async fn departed_person(install: &Install) -> Uuid {
    let app = install.app(true);
    let body = json!({"displayName": "Departed", "email": "departed@example.test"});
    let (status, person) = call(
        &app,
        Method::POST,
        "/api/people",
        &install.current,
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "departed created");
    let id = Uuid::parse_str(person["id"].as_str().unwrap()).unwrap();
    for statement in [
        "update core.person set created_at = now() - interval '60 days' where id = $1",
        "update core.manager_attachment set started_at = now() - interval '60 days', \
         ended_at = now() - interval '31 days' where person_id = $1",
    ] {
        sqlx::query(statement)
            .bind(id)
            .execute(&install.pool)
            .await
            .unwrap();
    }
    sqlx::query("insert into note (person_id, purpose, ciphertext) values ($1, 'note:1', 'x')")
        .bind(id)
        .execute(install.module_pool())
        .await
        .unwrap();
    id
}

#[tokio::test]
async fn the_retention_purge_runs_a_module_purge_hook_and_counts_a_failing_module() {
    with_install(|install| async move {
        // The erasure's own pool as the module role: closed before the database drop, also when
        // the scenario panics (testing.md).
        let erasure_db = bosco_core::module_database(&install.url, &PURGING).unwrap();
        let closer = erasure_db.clone();
        let run = tokio::spawn(retention_scenario(install, erasure_db)).await;
        closer.pool().close().await;
        if let Err(error) = run {
            std::panic::resume_unwind(error.into_panic());
        }
    })
    .await;
}

async fn retention_scenario(install: Install, erasure_db: ModuleDatabase) {
    {
        let compiled: Vec<(&'static dyn Module, ModuleDatabase)> = vec![(&PURGING, erasure_db)];
        let erasure = ErasureModules::new(&install.url, compiled).unwrap();
        let keys = bosco_core::manager_keys(install.pool.clone(), master_key());
        let settings = RetentionSettings {
            audit_log_days: None,
            departed_people_days: Some(30),
        };
        let retention = RetentionService::new(install.pool.clone()).with_module_purges(
            install.url.clone(),
            vec![
                ModuleRetention {
                    module: &PURGING,
                    days: 90,
                },
                ModuleRetention {
                    module: &UNSET,
                    days: 90,
                },
                // No purge hook in its manifest: skipped, as Nest skips `purge === undefined`.
                ModuleRetention {
                    module: &FIXTURE,
                    days: 90,
                },
            ],
        );
        let departed = departed_person(&install).await;

        // A failing module: counted in the erasure and in its purge; the others go on.
        FAIL.store(true, Ordering::SeqCst);
        let before = OffsetDateTime::now_utc();
        let run = retention
            .purge(before, settings, |step| erasure.erase(step, &keys))
            .await;
        assert_eq!(run, Err(RetentionFailed), "the run fails");
        let fixture = Some("fixture".to_owned());
        let unset = Some("never-set-up".to_owned());
        assert_eq!(
            purge_entries(&install).await,
            [
                (
                    None,
                    "departed-people erased=0 erasure_incomplete=1".to_owned()
                ),
                (fixture.clone(), "module failed=error".to_owned()),
                (unset.clone(), "module deleted=0".to_owned()),
            ],
            "failing run entries"
        );
        let left: i64 = sqlx::query_scalar("select count(*) from core.person where id = $1")
            .bind(departed)
            .fetch_one(&install.pool)
            .await
            .unwrap();
        assert_eq!(left, 1, "the departed person stays");

        // Then a clean run: the hook gets its cutoff, the departed person goes, module rows too.
        FAIL.store(false, Ordering::SeqCst);
        sqlx::query("delete from core.audit_log where action = 'purge'")
            .execute(&install.pool)
            .await
            .unwrap();
        retention
            .purge(before, settings, |step| erasure.erase(step, &keys))
            .await
            .unwrap();
        assert_eq!(
            CUTOFFS.lock().unwrap().as_slice(),
            [("fixture", before - Duration::days(90))],
            "only the set-up module's hook ran, with its cutoff"
        );
        assert_eq!(
            purge_entries(&install).await,
            [
                (None, "departed-people erased=1".to_owned()),
                (fixture, "module deleted=3".to_owned()),
                (unset, "module deleted=0".to_owned()),
            ],
            "clean run entries"
        );
        let notes: i64 = sqlx::query_scalar("select count(*) from note where person_id = $1")
            .bind(departed)
            .fetch_one(install.module_pool())
            .await
            .unwrap();
        assert_eq!(notes, 0, "module rows erased");
    }
}

/// The fixture whose purge hook dies midway (a crash, a killed process): nothing after the hook
/// runs.
struct Crashing;

impl Module for Crashing {
    fn manifest(&self) -> &'static ModuleManifest {
        &PURGING_MANIFEST
    }

    fn purge<'a>(
        &'a self,
        _older_than: OffsetDateTime,
        _db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<u64, ModuleError>> {
        Box::pin(async { panic!("simulated crash in the purge hook") })
    }
}

static CRASHING: Crashing = Crashing;

#[tokio::test]
async fn a_module_purge_leaves_its_pending_audit_entry_when_it_dies_midway() {
    with_install(|install| async move {
        let retention = RetentionService::new(install.pool.clone()).with_module_purges(
            install.url.clone(),
            vec![ModuleRetention {
                module: &CRASHING,
                days: 90,
            }],
        );
        let run = tokio::spawn(async move {
            retention
                .purge(
                    OffsetDateTime::now_utc(),
                    RetentionSettings::default(),
                    |_| async { Ok(()) },
                )
                .await
        })
        .await;
        assert!(run.is_err(), "the hook died");
        assert_eq!(
            purge_entries(&install).await,
            [(Some("fixture".to_owned()), "module pending".to_owned())],
            "the trace that the purge started"
        );
    })
    .await;
}
