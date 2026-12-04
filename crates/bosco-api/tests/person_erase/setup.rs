//! The install every scenario starts from: example-notes enabled, a probe module compiled in and
//! set up but not enabled, optionally a module named `career` set up (served by Nest), and
//! helpers to call the API and read rows.

use std::future::Future;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::Request;
use axum::http::{HeaderMap, Method, StatusCode};
use bosco_api::app::{AppOptions, build_app};
use bosco_api::modules::EnabledModules;
use bosco_api::session::{AuthMode, AuthState, WriteLimiter};
use bosco_contract::{
    Module, ModuleError, ModuleFuture, ModuleManifest, PersonId, PgPool, RightsService,
};
use bosco_core::MasterKey;
use bosco_module_example_notes::EXAMPLE_NOTES;
use serde_json::Value;
use sqlx::PgConnection;
use tower::ServiceExt;
use uuid::Uuid;

use crate::common::with_migrated_database;
use crate::fixture::{MASTER_KEY, ORIGIN, create_handover_queue};

const FIXTURE_MIGRATIONS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../modules/fixture/migrations"
);

const fn manifest(name: &'static str) -> ModuleManifest {
    ModuleManifest {
        name,
        version: "0.0.0",
        rights: &[],
        migrations_folder: FIXTURE_MIGRATIONS,
        events: &[],
        jobs: &[],
        purge: false,
    }
}

static PROBE_MANIFEST: ModuleManifest = manifest("erase-probe");
static CAREER_MANIFEST: ModuleManifest = manifest("career");

/// A module whose erase deletes the person's notes; a note with purpose `fail` makes it fail
/// after the delete, `sleep` makes it run a 60 s statement. Per row, so parallel scenarios do
/// not share a switch.
pub struct Probe(&'static ModuleManifest);

pub static PROBE: Probe = Probe(&PROBE_MANIFEST);
/// Stands for Nest's career module: same name, so the Rust erasure sees it as Nest-served.
static CAREER: Probe = Probe(&CAREER_MANIFEST);

impl Module for Probe {
    fn manifest(&self) -> &'static ModuleManifest {
        self.0
    }

    fn erase<'a>(
        &'a self,
        person: PersonId,
        connection: &'a mut PgConnection,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async move {
            let mode: Option<String> = sqlx::query_scalar(
                "select purpose from note where person_id = $1 and purpose in ('fail', 'sleep') \
                 limit 1",
            )
            .bind(person.0)
            .fetch_optional(&mut *connection)
            .await?;
            sqlx::query("delete from note where person_id = $1")
                .bind(person.0)
                .execute(&mut *connection)
                .await?;
            match mode.as_deref() {
                Some("fail") => Err(ModuleError::Other("probe failure".into())),
                Some(_) => {
                    sqlx::query("select pg_sleep(60)")
                        .execute(&mut *connection)
                        .await?;
                    Ok(())
                }
                None => Ok(()),
            }
        })
    }
}

pub struct Install {
    pub pool: PgPool,
    enabled: EnabledModules,
}

impl Install {
    /// The app in Google mode, with or without a master key.
    pub fn app(&self, master_key: bool) -> Router {
        let auth = AuthState {
            mode: AuthMode::Google {
                public_url: ORIGIN.to_owned(),
            },
            rights: RightsService::new(self.pool.clone(), false),
            pool: self.pool.clone(),
            write_limiter: Arc::new(WriteLimiter::default()),
        };
        self.app_with(auth, master_key)
    }

    pub fn app_with(&self, auth: AuthState, master_key: bool) -> Router {
        build_app(AppOptions {
            version: "0.0.0-test",
            web_dist: None,
            api_docs: false,
            auth: Some(auth),
            google: None,
            modules: self.enabled.clone(),
            currency: "EUR".to_owned(),
            master_key: master_key.then(|| MasterKey::from_bytes(&MASTER_KEY).unwrap()),
        })
    }
}

/// Runs `body` on a fresh [`Install`]; `career` also sets up a module named career.
pub async fn with_install<F, Fut>(career: bool, body: F)
where
    F: FnOnce(Install) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    with_migrated_database(move |pool, url| async move {
        let registered: [&'static dyn Module; 2] = [&EXAMPLE_NOTES, &PROBE];
        bosco_core::set_up_modules(&pool, &url, &registered, &registered)
            .await
            .unwrap();
        if career {
            let nest: [&'static dyn Module; 1] = [&CAREER];
            bosco_core::set_up_modules(&pool, &url, &nest, &nest)
                .await
                .unwrap();
        }
        create_handover_queue(&url);
        // The probe is compiled in and set up, but not enabled.
        let names = vec!["example-notes".to_owned()];
        let enabled = EnabledModules::new(names, &registered, &registered[..1], &url).unwrap();
        let module_pool = enabled.hosted[0].1.pool().clone();
        let run = tokio::spawn(body(Install { pool, enabled })).await;
        module_pool.close().await;
        if let Err(error) = run {
            std::panic::resume_unwind(error.into_panic());
        }
    })
    .await;
}

/// One request as the app's own browser would send it; `origin` false drops the Origin header.
pub async fn send(
    app: &Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    origin: bool,
    body: Option<Value>,
) -> (StatusCode, HeaderMap, Value) {
    let body = body.map(|body| body.to_string()).unwrap_or_default();
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost:3000")
        .header("content-type", "application/json")
        .header("content-length", body.len());
    if origin {
        request = request.header("origin", ORIGIN);
    }
    if let Some(token) = token {
        request = request.header("cookie", format!("__Host-bosco_session={token}"));
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, headers, body)
}

/// `DELETE /api/people/{id}`: status and body.
pub async fn erase(app: &Router, token: Option<&str>, id: &str) -> (StatusCode, Value) {
    let (status, _, body) = send(
        app,
        Method::DELETE,
        &format!("/api/people/{id}"),
        token,
        true,
        None,
    )
    .await;
    (status, body)
}

pub fn uuid(id: &str) -> Uuid {
    Uuid::parse_str(id).unwrap()
}

pub async fn count(pool: &PgPool, sql: &str, id: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
        .bind(uuid(id))
        .fetch_one(pool)
        .await
        .unwrap()
}

pub async fn people(pool: &PgPool, id: &str) -> i64 {
    count(pool, "select count(*) from core.person where id = $1", id).await
}

pub async fn probe_notes(pool: &PgPool, id: &str) -> i64 {
    let sql = "select count(*) from module_erase_probe.note where person_id = $1";
    count(pool, sql, id).await
}

pub async fn example_notes(pool: &PgPool, id: &str) -> i64 {
    let sql = "select count(*) from module_example_notes.note where person_id = $1";
    count(pool, sql, id).await
}

/// A probe row about the person (as the core's superuser: the probe is not enabled).
pub async fn add_probe_note(pool: &PgPool, id: &str, purpose: &str) {
    sqlx::query(
        "insert into module_erase_probe.note (person_id, purpose, ciphertext) values ($1, $2, '')",
    )
    .bind(uuid(id))
    .bind(purpose)
    .execute(pool)
    .await
    .unwrap();
}

pub async fn audit(
    pool: &PgPool,
    action: &str,
) -> Vec<(Option<Uuid>, Option<String>, Option<String>)> {
    sqlx::query_as(
        "select subject_person_id, module, purpose from core.audit_log where action = $1 \
         order by module, purpose",
    )
    .bind(action)
    .fetch_all(pool)
    .await
    .unwrap()
}

pub fn refusal(code: &str, status: u16, message: &str) -> Value {
    serde_json::json!({ "statusCode": status, "code": code, "message": message })
}
