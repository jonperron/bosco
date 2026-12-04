//! Core events for the modules, queued in pg-boss as Nest's `ModuleJobs.publish` queues them
//! (`apps/api/src/modules/module-jobs.ts`), so the Nest pg-boss workers run them.
//!
//! shortcut: during lot R4 the Rust API writes pg-boss's job row itself (user decision,
//! 2026-12-04), with the statement pg-boss 12.40 `send` runs; lot R6 replaces this with the Rust
//! job queue. A pg-boss upgrade that changes its insert must be mirrored here: the
//! `module_jobs` integration test compares the row with one pg-boss's own `send` writes.

use bosco_db::DriverError;
use sqlx::{PgConnection, Postgres, Transaction};

use crate::people::PersonHandedOver;

/// pg-boss's schema (Nest's `JOBS_SCHEMA`).
pub const JOBS_SCHEMA: &str = "pgboss";

/// The registered modules whose manifest handles `person.handed-over`, in registry order
/// (`apps/api/src/modules/registry.ts`: career, example-notes).
const PERSON_HANDED_OVER_SUBSCRIBERS: [&str; 2] = ["career", "example-notes"];

/// pg-boss 12.40's `insertJobs` statement for `send(name, data)` without options, notify off
/// (the module queues do not opt in), on the parent job table that routes to the queue's
/// partition. Only the queue name is bound (`$2`) where pg-boss inlines it as a literal.
const INSERT_JOB: &str = r#"
    INSERT INTO pgboss.job (
      id, name, data, priority, start_after, created_on, singleton_key, singleton_on, group_id,
      group_tier, expire_seconds, deletion_seconds, keep_until, retry_limit, retry_delay,
      retry_backoff, retry_delay_max, policy, dead_letter, heartbeat_seconds, blocked, blocking,
      pending_dependencies, trace_context
    )
    SELECT
      COALESCE(id, gen_random_uuid()) as id,
      $2::text as name,
      data,
      COALESCE(priority, 0) as priority,
      j.start_after,
      pgboss.job_now() as created_on,
      "singletonKey",
      CASE
        WHEN "singletonSeconds" IS NOT NULL THEN 'epoch'::timestamp + '1s'::interval * ("singletonSeconds"::float8 * floor(( date_part('epoch', pgboss.job_now()) + COALESCE("singletonOffset",0)::float8) / "singletonSeconds"::float8 ))
        ELSE NULL
        END as singleton_on,
      "groupId" as group_id,
      "groupTier" as group_tier,
      COALESCE("expireInSeconds", q.expire_seconds, 900) as expire_seconds,
      COALESCE("deleteAfterSeconds", q.deletion_seconds, 604800) as deletion_seconds,
      j.start_after + (COALESCE("retentionSeconds", q.retention_seconds, 1209600) * interval '1s') as keep_until,
      COALESCE("retryLimit", q.retry_limit, 2) as retry_limit,
      COALESCE("retryDelay", q.retry_delay, 0) as retry_delay,
      COALESCE("retryBackoff", q.retry_backoff, false) as retry_backoff,
      COALESCE("retryDelayMax", q.retry_delay_max) as retry_delay_max,
      q.policy,
      COALESCE("deadLetter", q.dead_letter) as dead_letter,
      COALESCE("heartbeatSeconds", q.heartbeat_seconds) as heartbeat_seconds,
      COALESCE(blocked, false) as blocked,
      COALESCE(blocking, false) as blocking,
      COALESCE("pendingDependencies", 0) as pending_dependencies,
      "__traceContext" as trace_context
    FROM (
      SELECT *, CASE
          WHEN (right("startAfter", 1) = 'Z' OR "startAfter" ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}') THEN CAST("startAfter" as timestamp with time zone)
          ELSE pgboss.job_now() + CAST(COALESCE("startAfter",'0') as interval)
          END as start_after
      FROM json_to_recordset($1::text::json) as x (
        id uuid, priority integer, data jsonb, "startAfter" text, "retryLimit" integer,
        "retryDelay" integer, "retryDelayMax" integer, "retryBackoff" boolean,
        "singletonKey" text, "singletonSeconds" integer, "singletonOffset" integer,
        "groupId" text, "groupTier" text, "expireInSeconds" integer,
        "deleteAfterSeconds" integer, "retentionSeconds" integer, "deadLetter" text,
        "heartbeatSeconds" integer, blocked boolean, blocking boolean,
        "pendingDependencies" integer, "__traceContext" jsonb
      )
    ) j
    LEFT JOIN pgboss.queue q ON q.name = $2::text
    ORDER BY "singletonKey"
    ON CONFLICT DO NOTHING
    RETURNING id
"#;

/// Why an event could not be queued; the caller rolls its transaction back.
#[derive(Debug, thiserror::Error)]
pub enum ModuleJobError {
    /// The insert failed: no pg-boss schema or queue (pg-boss never started), or the database.
    #[error("could not queue the module job: {0}")]
    Database(#[source] DriverError),
    /// pg-boss's insert kept no row: Nest's `sent()` treats that as lost work.
    #[error("pg-boss declined the module job")]
    Declined,
}

/// pg-boss's queue of a module (Nest's `moduleQueue`).
pub fn module_queue(module: &str) -> String {
    format!("bosco-module.{module}")
}

/// The queues `person.handed-over` goes to: one per enabled module that handles it, in the
/// order `BOSCO_MODULES` names them.
pub fn person_handed_over_queues(enabled_modules: &[String]) -> Vec<String> {
    enabled_modules
        .iter()
        .filter(|name| PERSON_HANDED_OVER_SUBSCRIBERS.contains(&name.as_str()))
        .map(|name| module_queue(name))
        .collect()
}

/// Nest's `ModuleJob` for the event: `managerId` is the previous manager, whose contract the
/// handlers get. Wrapped as pg-boss's `send` wraps it: a one-job recordset whose
/// `singletonOffset` is 0 (the other fields pg-boss sends are null, as absent ones read).
fn person_handed_over_recordset(event: &PersonHandedOver) -> String {
    let job = serde_json::json!([{
        "data": {
            "kind": "event",
            "name": "person.handed-over",
            "managerId": event.previous_manager_id.to_string(),
            "data": {
                "personId": event.person_id.to_string(),
                "previousManagerId": event.previous_manager_id.to_string(),
                "newManagerId": event.new_manager_id.to_string(),
            },
        },
        "singletonOffset": 0,
    }]);
    job.to_string()
}

/// Queues `person.handed-over` on each of `queues` inside `tx`, the handover's transaction: a
/// rolled back handover queues nothing.
pub async fn publish_person_handed_over(
    tx: &mut Transaction<'_, Postgres>,
    queues: &[String],
    event: &PersonHandedOver,
) -> Result<(), ModuleJobError> {
    let recordset = person_handed_over_recordset(event);
    for queue in queues {
        insert_recordset(tx, queue, &recordset).await?;
    }
    Ok(())
}

/// Queues one job carrying `data` (Nest's `ModuleJob`) on `queue`, on `connection`: a
/// transaction's to roll back with it.
pub(crate) async fn insert_job(
    connection: &mut PgConnection,
    queue: &str,
    data: &serde_json::Value,
) -> Result<(), ModuleJobError> {
    let recordset = serde_json::json!([{ "data": data, "singletonOffset": 0 }]).to_string();
    insert_recordset(connection, queue, &recordset).await
}

async fn insert_recordset(
    connection: &mut PgConnection,
    queue: &str,
    recordset: &str,
) -> Result<(), ModuleJobError> {
    let inserted = sqlx::query(INSERT_JOB)
        .bind(recordset)
        .bind(queue)
        .fetch_optional(connection)
        .await
        .map_err(|error| ModuleJobError::Database(error.into()))?;
    // `RETURNING id`: no row is a declined job.
    if inserted.is_none() {
        return Err(ModuleJobError::Declined);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queues_the_event_for_enabled_subscribers_only_in_enabled_order() {
        let enabled = ["example-notes", "unknown", "career"].map(String::from);
        assert_eq!(
            person_handed_over_queues(&enabled),
            ["bosco-module.example-notes", "bosco-module.career"]
        );
        assert!(person_handed_over_queues(&[]).is_empty());
    }

    #[test]
    fn wraps_the_event_as_nest_module_job() {
        let id = |n: u128| uuid::Uuid::from_u128(n);
        let event = PersonHandedOver {
            person_id: id(1),
            previous_manager_id: id(2),
            new_manager_id: id(3),
        };
        let recordset: serde_json::Value =
            serde_json::from_str(&person_handed_over_recordset(&event)).unwrap();
        assert_eq!(recordset[0]["data"]["managerId"], id(2).to_string());
        assert_eq!(
            recordset[0]["data"]["data"]["newManagerId"],
            id(3).to_string()
        );
        assert_eq!(recordset[0]["data"]["kind"], "event");
    }
}
