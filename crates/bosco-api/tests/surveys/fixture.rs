//! Shared setup of the surveys scenarios: a throwaway compose database with the module set up
//! as its own role, two signed-in managers (`author`, `other`), one app with surveys enabled
//! and the erase route wired as production does, a job runner, and an in-process SMTP sink
//! that keeps every mail (no external service).

use std::future::Future;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::Request;
use axum::http::{Method, StatusCode};
use bosco_api::app::{AppOptions, build_app};
use bosco_api::modules::EnabledModules;
use bosco_api::session::{AuthMode, AuthState, WriteLimiter};
use bosco_contract::jobs::{JobRunner, RunnerConfig};
use bosco_contract::{Mailer, Module, ModuleDatabase, ModuleServices, PgPool, RightsService};
use bosco_core::accounts::{OidcIdentity, upsert_account_from_oidc};
use bosco_core::sessions::create_session;
use bosco_module_surveys::SURVEYS;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tower::ServiceExt;

use crate::common::with_migrated_database;

pub const ORIGIN: &str = "http://localhost:3000";
/// The install's address the core gives the module: not the requests' Origin, so a link built
/// from a request header would show.
pub const PUBLIC_URL: &str = "https://surveys.example.test";
pub const SURVEYS_PATH: &str = "/api/modules/surveys/surveys";
pub const FORM_PATH: &str = "/api/public/modules/surveys/form";
pub const ANSWERS_PATH: &str = "/api/public/modules/surveys/answers";

/// One mail as the sink took it: the recipient address and the raw data.
#[derive(Debug, Clone)]
pub struct Received {
    pub to: String,
    pub data: String,
}

impl Received {
    /// The token of the link the mail carries.
    pub fn token(&self) -> String {
        let start = self.data.find("/s#").expect("a link") + 3;
        self.data[start..start + 43].to_owned()
    }
}

/// A minimal SMTP server on a loopback port that accepts and records every mail.
async fn start_sink() -> (SocketAddr, Arc<Mutex<Vec<Received>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let mails = Arc::new(Mutex::new(Vec::new()));
    let store = Arc::clone(&mails);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(session(socket, Arc::clone(&store)));
        }
    });
    (address, mails)
}

async fn session(socket: TcpStream, store: Arc<Mutex<Vec<Received>>>) {
    let (read, mut write) = socket.into_split();
    let mut lines = BufReader::new(read).lines();
    write.write_all(b"220 sink ESMTP\r\n").await.unwrap();
    let mut to = String::new();
    while let Ok(Some(line)) = lines.next_line().await {
        let upper = line.to_ascii_uppercase();
        if upper.starts_with("RCPT TO:") {
            to = line[8..].trim().trim_matches(['<', '>']).to_owned();
        } else if upper == "DATA" {
            write.write_all(b"354 go ahead\r\n").await.unwrap();
            let mut data = String::new();
            while let Ok(Some(body_line)) = lines.next_line().await {
                if body_line == "." {
                    break;
                }
                data.push_str(&body_line);
                data.push('\n');
            }
            let to = std::mem::take(&mut to);
            store.lock().unwrap().push(Received { to, data });
        } else if upper == "QUIT" {
            write.write_all(b"221 bye\r\n").await.unwrap();
            return;
        }
        write.write_all(b"250 OK\r\n").await.unwrap();
    }
}

/// A signed-in manager, linked to their person: (session token, person id).
pub async fn manager(pool: &PgPool, name: &str) -> (String, String) {
    let identity = OidcIdentity {
        subject: format!("sub-{name}"),
        email: format!("{name}@example.test"),
        display_name: format!("Manager {name}"),
    };
    let account = upsert_account_from_oidc(pool, &identity).await.unwrap();
    let token = create_session(pool, account.id, 3600).await.unwrap().token;
    (token, account.person_id.unwrap().to_string())
}

/// `method` on `uri` from the app's origin; an empty `token` sends no session cookie.
pub async fn call(
    app: &Router,
    method: Method,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let body = body.map(|body| body.to_string()).unwrap_or_default();
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("origin", ORIGIN)
        .header("content-type", "application/json")
        .header("content-length", body.len());
    if !token.is_empty() {
        request = request.header("cookie", format!("__Host-bosco_session={token}"));
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// Three questions, one of each kind.
pub fn questions() -> Value {
    json!([
        {"kind": "scale", "prompt": "How is the pace?"},
        {"kind": "choice", "prompt": "Best day for the demo?", "options": ["Monday", "Friday"]},
        {"kind": "text", "prompt": "Anything else?"},
    ])
}

pub struct Fixture {
    pub pool: PgPool,
    pub module: ModuleDatabase,
    pub app: Router,
    pub mails: Arc<Mutex<Vec<Received>>>,
    pub sink: SocketAddr,
    pub author: String,
    pub author_id: String,
    pub other: String,
}

impl Fixture {
    /// A person `token`'s manager now manages; their email is `<name>@example.test`.
    pub async fn person(&self, token: &str, name: &str) -> String {
        let body =
            json!({"displayName": name, "email": format!("{}@example.test", name.to_lowercase())});
        let (status, person) =
            call(&self.app, Method::POST, "/api/people", token, Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "person {name}");
        person["id"].as_str().unwrap().to_owned()
    }

    /// Kim, Sam and Lee, managed by `token`'s manager: the fewest a survey opens with.
    pub async fn three(&self, token: &str) -> [String; 3] {
        [
            self.person(token, "Kim").await,
            self.person(token, "Sam").await,
            self.person(token, "Lee").await,
        ]
    }

    /// A draft by `token` asking `people`; panics unless 201.
    pub async fn draft(&self, token: &str, people: &[&str]) -> String {
        let body = json!({"title": "Q4 team health", "language": "en",
            "questions": questions(), "personIds": people});
        let (status, survey) = call(&self.app, Method::POST, SURVEYS_PATH, token, Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "created: {survey}");
        survey["id"].as_str().unwrap().to_owned()
    }

    /// `POST /surveys/{id}/<action>` as `token`.
    pub async fn act(&self, token: &str, id: &str, action: &str) -> (StatusCode, Value) {
        let uri = format!("{SURVEYS_PATH}/{id}/{action}");
        call(&self.app, Method::POST, &uri, token, None).await
    }

    pub async fn read(&self, token: &str, id: &str) -> (StatusCode, Value) {
        call(
            &self.app,
            Method::GET,
            &format!("{SURVEYS_PATH}/{id}"),
            token,
            None,
        )
        .await
    }

    /// The public form for `token`, with no session.
    pub async fn form(&self, token: &str) -> (StatusCode, Value) {
        call(
            &self.app,
            Method::POST,
            FORM_PATH,
            "",
            Some(json!({"token": token})),
        )
        .await
    }

    /// Answers with `token`, with no session.
    pub async fn answer(&self, token: &str, answers: Value) -> (StatusCode, Value) {
        let body = json!({"token": token, "answers": answers});
        call(&self.app, Method::POST, ANSWERS_PATH, "", Some(body)).await
    }

    /// Runs the queued survey jobs until none is left.
    pub async fn run_jobs(&self) {
        let services = Arc::new(
            ModuleServices::new(
                self.pool.clone(),
                Arc::new(bosco_core::manager_keys(self.pool.clone(), None)),
                RightsService::new(self.pool.clone(), false),
                "EUR".into(),
            )
            .with_mailer(Some(mailer(self.sink)))
            .with_public_url(PUBLIC_URL.to_owned()),
        );
        let config = RunnerConfig {
            poll_interval: Duration::from_millis(20),
            ..RunnerConfig::default()
        };
        let hosted: [(&'static dyn Module, ModuleDatabase); 1] = [(&SURVEYS, self.module.clone())];
        let runner = JobRunner::start(services, &hosted, config);
        let started = Instant::now();
        loop {
            let open: i64 = sqlx::query_scalar(
                "select count(*) from bosco_jobs.job where queue = 'bosco-module.surveys' \
                 and state in ('pending', 'active')",
            )
            .fetch_one(&self.pool)
            .await
            .unwrap();
            if open == 0 {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(30), "jobs drained");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        runner.stop().await;
    }

    /// The mails sent so far, oldest first.
    pub fn sent(&self) -> Vec<Received> {
        self.mails.lock().unwrap().clone()
    }

    /// The newest mail to `name`.
    pub fn last_mail_to(&self, name: &str) -> Received {
        let address = format!("{}@example.test", name.to_lowercase());
        self.sent()
            .into_iter()
            .rev()
            .find(|mail| mail.to == address)
            .unwrap_or_else(|| panic!("a mail to {name}"))
    }
}

fn mailer(address: SocketAddr) -> Mailer {
    Mailer::new(&format!("smtp://{address}"), "Bosco <bosco@example.test>").unwrap()
}

/// Runs `body` on a fresh [`Fixture`], then closes the module pool, also when `body` panics.
pub async fn with_fixture<F, Fut>(body: F)
where
    F: FnOnce(Fixture) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    with_migrated_database(|pool, url| async move {
        let registered: [&'static dyn Module; 1] = [&SURVEYS];
        bosco_core::set_up_modules(&pool, &url, &registered, &registered)
            .await
            .unwrap();
        let enabled =
            EnabledModules::new(vec!["surveys".into()], &registered, &registered, &url).unwrap();
        let module = enabled.hosted[0].1.clone();
        let (sink, mails) = start_sink().await;
        let app = build_app(AppOptions {
            version: "0.0.0-test",
            web_dist: None,
            api_docs: false,
            auth: Some(AuthState {
                mode: AuthMode::Google {
                    public_url: ORIGIN.to_owned(),
                },
                rights: RightsService::new(pool.clone(), false),
                pool: pool.clone(),
                write_limiter: Arc::new(WriteLimiter::default()),
            }),
            google: None,
            modules: enabled,
            currency: "EUR".to_owned(),
            master_key: None,
            mailer: Some(mailer(sink)),
            trusted_proxies: Default::default(),
            public_url: PUBLIC_URL.to_owned(),
        });
        let (author, author_id) = manager(&pool, "author").await;
        let (other, _) = manager(&pool, "other").await;
        let fixture = Fixture {
            pool,
            module: module.clone(),
            app,
            mails,
            sink,
            author,
            author_id,
            other,
        };
        let run = tokio::spawn(async move { body(fixture).await }).await;
        module.pool().close().await;
        if let Err(error) = run {
            std::panic::resume_unwind(error.into_panic());
        }
    })
    .await;
}
