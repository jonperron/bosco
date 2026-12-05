//! The contract's `people:email` and `mail` rights (spec C1, C2): rows of right present/absent x
//! the target's current manager / previous manager / a manager who never managed them, against
//! a real Postgres, and the mail path through an in-process SMTP sink (no external service).

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

#[path = "../../bosco-contract/tests/common/mod.rs"]
mod common;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use bosco_contract::{
    ContractError, Mailer, ModuleManifest, ModuleRight, ModuleServices, RightsService,
};
use bosco_core::manager_keys;
use common::fixture::{Actor, assert_rows, build_fixture};
use common::with_migrated_pool;
use sqlx::PgPool;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use uuid::Uuid;

static WITH_RIGHTS: ModuleManifest = ModuleManifest {
    name: "mail-test",
    version: "0.0.0",
    rights: &[ModuleRight::PeopleEmail, ModuleRight::Mail],
    migrations: bosco_contract::ModuleMigrations::NONE,
    events: &[],
    jobs: &[],
    purge: false,
};

/// Every other right, so neither call rides on `people:read`.
static WITHOUT_RIGHTS: ModuleManifest = ModuleManifest {
    rights: &[
        ModuleRight::PeopleRead,
        ModuleRight::Crypto,
        ModuleRight::Jobs,
    ],
    ..WITH_RIGHTS
};

const FROM: &str = "Bosco <bosco@example.test>";

/// One mail as the sink took it.
#[derive(Debug, Clone)]
struct Received {
    from: String,
    to: Vec<String>,
    data: String,
}

/// A minimal SMTP server on a loopback port: accepts every session, records each mail, and
/// refuses every recipient with a 550 when `refuse` is set.
async fn start_sink(refuse: bool) -> (SocketAddr, Arc<Mutex<Vec<Received>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let mails = Arc::new(Mutex::new(Vec::new()));
    let store = Arc::clone(&mails);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(session(socket, Arc::clone(&store), refuse));
        }
    });
    (address, mails)
}

async fn session(socket: TcpStream, store: Arc<Mutex<Vec<Received>>>, refuse: bool) {
    let (read, mut write) = socket.into_split();
    let mut lines = BufReader::new(read).lines();
    write.write_all(b"220 sink ESMTP\r\n").await.unwrap();
    let (mut from, mut to) = (String::new(), Vec::new());
    while let Ok(Some(line)) = lines.next_line().await {
        let upper = line.to_ascii_uppercase();
        let reply: &[u8] = if upper.starts_with("EHLO") || upper.starts_with("HELO") {
            b"250 sink\r\n"
        } else if upper.starts_with("MAIL FROM:") {
            from = line[10..].trim().to_owned();
            b"250 OK\r\n"
        } else if upper.starts_with("RCPT TO:") {
            if refuse {
                b"550 5.1.1 <someone@example.test>: Recipient address rejected\r\n"
            } else {
                to.push(line[8..].trim().to_owned());
                b"250 OK\r\n"
            }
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
            store.lock().unwrap().push(Received {
                from: std::mem::take(&mut from),
                to: std::mem::take(&mut to),
                data,
            });
            b"250 queued\r\n"
        } else if upper == "QUIT" {
            write.write_all(b"221 bye\r\n").await.unwrap();
            return;
        } else {
            b"250 OK\r\n"
        };
        write.write_all(reply).await.unwrap();
    }
}

fn services(pool: &PgPool, mailer: Option<Mailer>) -> Arc<ModuleServices> {
    let keys = Arc::new(manager_keys(pool.clone(), None));
    let rights = RightsService::new(pool.clone(), false);
    Arc::new(ModuleServices::new(pool.clone(), keys, rights, "EUR".into()).with_mailer(mailer))
}

fn mailer(address: SocketAddr) -> Mailer {
    Mailer::new(&format!("smtp://{address}"), FROM).unwrap()
}

/// `(actor, subject, module, purpose)` of every `mail` audit entry, oldest first.
async fn mail_audit(
    pool: &PgPool,
) -> Vec<(Option<Uuid>, Option<Uuid>, Option<String>, Option<String>)> {
    sqlx::query_as(
        "select actor_person_id, subject_person_id, module, purpose from core.audit_log
         where action = 'mail' order by occurred_at, id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn person_email_and_mail_follow_the_right_and_the_current_attachment() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let (address, mails) = start_sink(false).await;
        let services = services(&pool, Some(mailer(address)));
        let rights = RightsService::new(pool.clone(), false);
        let target = fixture.target;

        let mut failures = Vec::new();
        for (manifest, has_right) in [(&WITH_RIGHTS, true), (&WITHOUT_RIGHTS, false)] {
            let right = if has_right { "right" } else { "no right" };
            for actor in [Actor::Current, Actor::Previous, Actor::Other] {
                let manager = fixture.manager(&rights, actor).await.unwrap();
                let core = services.contract(manifest, manager);
                let current = actor == Actor::Current;

                let email = match core.find_person_email(target).await {
                    Ok(Some(email)) => format!("email {email}"),
                    Ok(None) => "none".to_owned(),
                    Err(ContractError::MissingRight { right, .. }) => {
                        format!("missing {}", right.as_str())
                    }
                    Err(other) => format!("error {other}"),
                };
                let expected = match (has_right, current) {
                    (true, true) => "email target@example.test",
                    (true, false) => "none",
                    (false, _) => "missing people:email",
                };
                if email != expected {
                    let name = actor.name();
                    failures.push(format!(
                        "{right} x {name} x email: {email}, want {expected}"
                    ));
                }

                let sent = match core.send_mail(target, "Team survey", "Hello\nBye").await {
                    Ok(true) => "sent".to_owned(),
                    Ok(false) => "not managed".to_owned(),
                    Err(ContractError::MissingRight { right, .. }) => {
                        format!("missing {}", right.as_str())
                    }
                    Err(other) => format!("error {other}"),
                };
                let expected = match (has_right, current) {
                    (true, true) => "sent",
                    (true, false) => "not managed",
                    (false, _) => "missing mail",
                };
                if sent != expected {
                    let name = actor.name();
                    failures.push(format!("{right} x {name} x mail: {sent}, want {expected}"));
                }
            }
        }
        assert_rows("people:email and mail", failures);

        // One mail, to the address core holds, plain text, from SMTP_FROM.
        let received = mails.lock().unwrap().clone();
        assert_eq!(received.len(), 1, "one mail: {received:?}");
        let mail = &received[0];
        assert_eq!(mail.from, "<bosco@example.test>", "envelope sender");
        assert_eq!(mail.to, ["<target@example.test>"], "envelope recipient");
        assert!(
            mail.data.contains("Subject: Team survey"),
            "subject: {}",
            mail.data
        );
        assert!(
            mail.data.contains("To: target@example.test"),
            "to header: {}",
            mail.data
        );
        assert!(
            mail.data.contains("text/plain"),
            "plain text: {}",
            mail.data
        );
        assert!(mail.data.contains("Hello\nBye"), "body: {}", mail.data);

        // One audit entry: who, to which person, which module; no body, no address.
        let current = fixture.person(Actor::Current).0;
        let expected = vec![(
            Some(current),
            Some(target.0),
            Some("mail-test".to_owned()),
            None,
        )];
        assert_eq!(mail_audit(&pool).await, expected, "audit entries");
    })
    .await;
}

#[tokio::test]
async fn mail_refuses_bad_input_a_missing_server_and_reports_a_refusal_without_its_text() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let rights = RightsService::new(pool.clone(), false);
        let manager = || fixture.manager(&rights, Actor::Current);
        let target = fixture.target;

        // No SMTP settings: the right is declared but nothing can be sent (startup refuses
        // such a module; the contract still fails loudly rather than dropping the mail).
        let unconfigured = services(&pool, None).contract(&WITH_RIGHTS, manager().await.unwrap());
        let result = unconfigured.send_mail(target, "Subject", "Body").await;
        assert!(
            matches!(result, Err(ContractError::MailNotConfigured)),
            "{result:?}"
        );

        let (address, mails) = start_sink(false).await;
        let core =
            services(&pool, Some(mailer(address))).contract(&WITH_RIGHTS, manager().await.unwrap());
        let too_long = "x".repeat(201);
        let huge = "x".repeat(64 * 1024 + 1);
        for (case, subject, body) in [
            (
                "header injection",
                "Hi\r\nBcc: someone@example.test",
                "Body",
            ),
            ("blank subject", "  ", "Body"),
            ("subject over 200", too_long.as_str(), "Body"),
            ("body over 64 KiB", "Subject", huge.as_str()),
        ] {
            let result = core.send_mail(target, subject, body).await;
            assert!(
                matches!(result, Err(ContractError::MailInvalid)),
                "{case}: {result:?}"
            );
        }
        assert!(mails.lock().unwrap().is_empty(), "nothing sent");
        assert!(
            mail_audit(&pool).await.is_empty(),
            "no audit entry for refused input"
        );

        // The server refuses the recipient: a typed error that does not repeat the server's
        // text (it names the address). The attempt was audited before the send.
        let (address, _) = start_sink(true).await;
        let core =
            services(&pool, Some(mailer(address))).contract(&WITH_RIGHTS, manager().await.unwrap());
        let result = core.send_mail(target, "Subject", "Body").await;
        match result {
            Err(error @ ContractError::MailRejected) => {
                assert!(!error.to_string().contains("example.test"), "{error}");
            }
            other => panic!("refused recipient: {other:?}"),
        }
        assert_eq!(mail_audit(&pool).await.len(), 1, "the attempt is audited");

        // No trace, no mail: an audit write that fails sends nothing.
        let (address, mails) = start_sink(false).await;
        let core =
            services(&pool, Some(mailer(address))).contract(&WITH_RIGHTS, manager().await.unwrap());
        sqlx::query("alter table core.audit_log rename to audit_log_away")
            .execute(&pool)
            .await
            .unwrap();
        let result = core.send_mail(target, "Subject", "Body").await;
        sqlx::query("alter table core.audit_log_away rename to audit_log")
            .execute(&pool)
            .await
            .unwrap();
        assert!(
            matches!(result, Err(ContractError::AuditUnavailable)),
            "{result:?}"
        );
        assert!(
            mails.lock().unwrap().is_empty(),
            "nothing sent without a trace"
        );
    })
    .await;
}

/// Stores `count` `mail` entries by `actor`, stamped `age` ago (a Postgres interval).
async fn insert_mail_entries(pool: &PgPool, actor: Uuid, count: i32, age: &str) {
    sqlx::query(
        "insert into core.audit_log (occurred_at, actor_person_id, action, module)
         select now() - $3::interval, $1, 'mail', 'mail-test' from generate_series(1, $2)",
    )
    .bind(actor)
    .bind(count)
    .bind(age)
    .execute(pool)
    .await
    .unwrap();
}

/// `mail` entries by `actor` in the last hour.
async fn mails_in_the_last_hour(pool: &PgPool, actor: Uuid) -> i64 {
    sqlx::query_scalar(
        "select count(*) from core.audit_log where action = 'mail' and actor_person_id = $1
           and occurred_at > now() - interval '1 hour'",
    )
    .bind(actor)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn mail_is_capped_at_100_per_manager_over_a_sliding_hour() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let rights = RightsService::new(pool.clone(), false);
        let (address, mails) = start_sink(false).await;
        let core = services(&pool, Some(mailer(address))).contract(
            &WITH_RIGHTS,
            fixture.manager(&rights, Actor::Current).await.unwrap(),
        );
        let current = fixture.person(Actor::Current).0;
        let target = fixture.target;

        // Another manager's full hour does not count; nor does an entry older than an hour.
        insert_mail_entries(&pool, fixture.person(Actor::Other).0, 100, "10 minutes").await;
        insert_mail_entries(&pool, current, 1, "61 minutes").await;
        insert_mail_entries(&pool, current, 98, "30 minutes").await;
        insert_mail_entries(&pool, current, 1, "20 minutes").await;

        let result = core.send_mail(target, "Subject", "Body").await;
        assert!(matches!(result, Ok(true)), "100th mail: {result:?}");
        let result = core.send_mail(target, "Subject", "Body").await;
        match result {
            // The 30-minute-old entries leave the window first.
            Err(ContractError::MailRateLimited {
                retry_after_seconds,
            }) => assert!(
                (1700..=1800).contains(&retry_after_seconds),
                "retry after {retry_after_seconds}"
            ),
            other => panic!("101st mail: {other:?}"),
        }
        assert_eq!(mails.lock().unwrap().len(), 1, "only the 100th mail left");
        assert_eq!(
            mails_in_the_last_hour(&pool, current).await,
            100,
            "a refused mail is not audited"
        );

        // An hour later for the 98 oldest: the window slides and slots free up.
        sqlx::query(
            "update core.audit_log set occurred_at = occurred_at - interval '31 minutes'
             where actor_person_id = $1 and occurred_at < now() - interval '25 minutes'",
        )
        .bind(current)
        .execute(&pool)
        .await
        .unwrap();
        let result = core.send_mail(target, "Subject", "Body").await;
        assert!(
            matches!(result, Ok(true)),
            "after the window slid: {result:?}"
        );
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn concurrent_mails_cannot_both_take_the_last_slot() {
    const SENDERS: usize = 8;
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let rights = RightsService::new(pool.clone(), false);
        let (address, mails) = start_sink(false).await;
        let core = services(&pool, Some(mailer(address))).contract(
            &WITH_RIGHTS,
            fixture.manager(&rights, Actor::Current).await.unwrap(),
        );
        let current = fixture.person(Actor::Current).0;
        let target = fixture.target;
        insert_mail_entries(&pool, current, 99, "5 minutes").await;

        // Open the connections first, so the sends race each other rather than the pool.
        let mut warm = tokio::task::JoinSet::new();
        for _ in 0..SENDERS {
            let pool = pool.clone();
            warm.spawn(async move { sqlx::query("select pg_sleep(0.1)").execute(&pool).await });
        }
        while let Some(warmed) = warm.join_next().await {
            warmed.unwrap().unwrap();
        }
        let mut sends = tokio::task::JoinSet::new();
        for _ in 0..SENDERS {
            let core = core.clone();
            sends.spawn(async move { core.send_mail(target, "Subject", "Body").await });
        }
        let results = sends.join_all().await;
        let sent = results
            .iter()
            .filter(|result| matches!(result, Ok(true)))
            .count();
        let limited = results
            .iter()
            .filter(|result| matches!(result, Err(ContractError::MailRateLimited { .. })))
            .count();
        assert_eq!(
            (sent, limited),
            (1, SENDERS - 1),
            "one slot left: {results:?}"
        );
        assert_eq!(mails.lock().unwrap().len(), 1, "one mail left");
        assert_eq!(
            mails_in_the_last_hour(&pool, current).await,
            100,
            "audit entries"
        );
    })
    .await;
}
