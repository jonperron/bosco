//! The `person.handed-over` job row the Rust handover writes is the row pg-boss's own `send`
//! writes for the same event: pg-boss (the version in `pnpm-lock.yaml`, run by Node from
//! `apps/api`) creates its schema and the module queue with Nest's `QUEUE_OPTIONS`, sends the
//! event as `ModuleJobs.publish` does, then the Rust handover publishes it, and every column
//! but the generated id and the insert times is compared. Needs `pnpm install` and node.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

#[allow(dead_code)]
mod common;

use std::process::Command;

use bosco_contract::RightsService;
use bosco_contract::module_jobs::{person_handed_over_queues, publish_person_handed_over};
use bosco_contract::people::PeopleService;
use bosco_contract::validation::Email;
use common::fixture::{Actor, build_fixture};
use common::with_migrated_pool;
use serde_json::{Value, json};
use sqlx::PgPool;

/// The Rust subscriber list follows the Nest registry: every registered module whose manifest
/// handles `person.handed-over`, and no other.
#[test]
fn the_subscribers_are_the_registered_modules_handling_the_event() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let registry =
        std::fs::read_to_string(format!("{root}/apps/api/src/modules/registry.ts")).unwrap();
    let registered: Vec<String> = registry
        .split("from '@bosco/module-")
        .skip(1)
        .filter_map(|rest| rest.split('\'').next())
        .filter(|name| *name != "sdk")
        .map(str::to_owned)
        .collect();
    assert!(!registered.is_empty(), "no module found in registry.ts");
    let handling: Vec<String> = registered
        .iter()
        .filter(|name| {
            let manifest =
                std::fs::read_to_string(format!("{root}/modules/{name}/src/index.ts")).unwrap();
            manifest.contains("events: { 'person.handed-over'")
        })
        .map(|name| format!("bosco-module.{name}"))
        .collect();
    assert_eq!(
        handling.len(),
        2,
        "career and example-notes handle it today"
    );
    assert_eq!(person_handed_over_queues(&registered), handling);
}

/// `ModuleJobs.start` (queue options) then `ModuleJobs.publish` (send), as Nest runs them.
/// `start` adds `deleteAfterSeconds` (`JOB_RETENTION_DAYS`) to `QUEUE_OPTIONS`.
/// Nest passes `{ db: fromDrizzle(tx, sql) }` to `send`: it only picks the connection.
const PG_BOSS_SEND: &str = r#"
import { PgBoss } from 'pg-boss';
const [url, queue, data] = process.argv.slice(1);
const boss = new PgBoss({ connectionString: url, schema: 'pgboss', max: 2 });
boss.on('error', (error) => { console.error(error); process.exitCode = 1; });
await boss.start();
const options = {
  retryLimit: 3, retryDelay: 5, retryBackoff: true, retryDelayMax: 300,
  retentionSeconds: 10 * 365 * 24 * 3600, deleteAfterSeconds: 7 * 24 * 3600,
};
await boss.createQueue(queue, options);
await boss.updateQueue(queue, options);
const id = await boss.send(queue, JSON.parse(data));
if (id === null) throw new Error('pg-boss declined the job.');
await boss.stop({ graceful: false });
"#;

/// The columns compared: everything pg-boss stores, but the id and the insert-time stamps
/// (their spans are compared instead).
const JOB_ROW: &str = "select (to_jsonb(j) - 'id' - 'created_on' - 'start_after' - 'keep_until' \
     - 'singleton_on' || jsonb_build_object(
       'retained_for', extract(epoch from keep_until - start_after),
       'starts_at_insert', start_after = created_on))::text as row
     from pgboss.job j where name = $1 order by created_on";

fn database_url(pool_database: &str) -> String {
    let base = std::env::var("DATABASE_URL").unwrap();
    let (server, _) = base.split('?').next().unwrap().rsplit_once('/').unwrap();
    format!("{server}/{pool_database}")
}

async fn job_rows(pool: &PgPool, queue: &str) -> Vec<Value> {
    let rows: Vec<String> = sqlx::query_scalar(JOB_ROW)
        .bind(queue)
        .fetch_all(pool)
        .await
        .unwrap();
    rows.iter()
        .map(|row| serde_json::from_str(row).unwrap())
        .collect()
}

#[tokio::test]
async fn the_rust_handover_writes_the_job_row_pg_boss_send_writes() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let rights = RightsService::new(pool.clone(), false);
        let queues = person_handed_over_queues(&["example-notes".to_owned()]);
        let queue = queues[0].clone();
        let event = json!({
            "kind": "event",
            "name": "person.handed-over",
            "managerId": fixture.person(Actor::Current).0.to_string(),
            "data": {
                "personId": fixture.target.0.to_string(),
                "previousManagerId": fixture.person(Actor::Current).0.to_string(),
                "newManagerId": fixture.person(Actor::Other).0.to_string(),
            },
        });

        let database: String = sqlx::query_scalar("select current_database()")
            .fetch_one(&pool)
            .await
            .unwrap();
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../apps/api");
        let node = Command::new("node")
            .current_dir(root)
            .args(["--input-type=module", "-e", PG_BOSS_SEND])
            .args([database_url(&database), queue.clone(), event.to_string()])
            .output()
            .unwrap();
        assert!(
            node.status.success(),
            "pg-boss send failed: {}",
            String::from_utf8_lossy(&node.stderr)
        );

        let manager = fixture.manager(&rights, Actor::Current).await.unwrap();
        let person = rights.managed(&manager, fixture.target).await.unwrap();
        let mut tx = pool.begin().await.unwrap();
        let email = Email::parse("other@example.test").unwrap();
        let handed_over = PeopleService::hand_over(&mut tx, &person, &email)
            .await
            .unwrap();
        publish_person_handed_over(&mut tx, &queues, &handed_over)
            .await
            .unwrap();
        tx.commit().await.unwrap();

        let rows = job_rows(&pool, &queue).await;
        assert_eq!(
            rows.len(),
            2,
            "one row from pg-boss, one from Rust: {rows:?}"
        );
        println!("compared job row (pg-boss and Rust): {}", rows[0]);
        assert_eq!(rows[1], rows[0], "the Rust row differs from pg-boss's");
        assert_eq!(rows[0]["data"], event, "the job carries Nest's ModuleJob");
        assert_eq!(rows[0]["retry_limit"], 3, "the queue's options apply");
        assert_eq!(rows[0]["state"], "created");
        assert_eq!(handed_over.new_manager_id, fixture.person(Actor::Other).0);
    })
    .await;
}

#[tokio::test]
async fn a_failed_publication_leaves_the_handover_rolled_back() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let rights = RightsService::new(pool.clone(), false);
        let manager = fixture.manager(&rights, Actor::Current).await.unwrap();
        let person = rights.managed(&manager, fixture.target).await.unwrap();
        let mut tx = pool.begin().await.unwrap();
        let email = Email::parse("other@example.test").unwrap();
        let handed_over = PeopleService::hand_over(&mut tx, &person, &email)
            .await
            .unwrap();
        // No pg-boss schema: pg-boss never started on this database.
        let queues = person_handed_over_queues(&["career".to_owned()]);
        let published = publish_person_handed_over(&mut tx, &queues, &handed_over).await;
        assert!(published.is_err(), "published without a pg-boss schema");
        drop(tx);

        let still: bool = sqlx::query_scalar(
            "select exists (select 1 from core.manager_attachment
             where person_id = $1 and manager_id = $2 and ended_at is null)",
        )
        .bind(fixture.target.0)
        .bind(fixture.person(Actor::Current).0)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(still, "the handover was committed without its event");
    })
    .await;
}
