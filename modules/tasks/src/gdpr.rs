//! The GDPR hooks: the export of the exporting manager's tasks linked to the person, and the
//! erasure of every task linked to them or written by them. Free text naming a person is not
//! searched (as elsewhere).

use bosco_contract::{CoreContract, JsTime, ModuleDatabase, ModuleError, PersonId};
use serde::Serialize;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::store;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ExportedTask {
    id: Uuid,
    title: String,
    notes: String,
    due_date: Option<String>,
    start_time: Option<String>,
    duration_minutes: Option<i32>,
    done_at: Option<JsTime>,
    created_at: JsTime,
}

/// Only the exporting manager's own tasks: nobody else ever sees a task.
pub async fn export(
    person: PersonId,
    core: &CoreContract,
    db: &ModuleDatabase,
) -> Result<Value, ModuleError> {
    let rows = store::about(db.pool(), core.manager_id().0, person.0).await?;
    let tasks: Vec<ExportedTask> = rows
        .into_iter()
        .map(|row| ExportedTask {
            id: row.id,
            title: row.title,
            notes: row.notes,
            due_date: row.schedule.due_date,
            start_time: row.schedule.start_time,
            duration_minutes: row.schedule.duration_minutes,
            done_at: row.done_at.map(JsTime),
            created_at: JsTime(row.created_at),
        })
        .collect();
    Ok(serde_json::json!({ "tasks": tasks }))
}

/// Deletes the tasks linked to the person and the tasks they wrote as a manager. Idempotent.
pub async fn erase(person: PersonId, connection: &mut PgConnection) -> Result<(), ModuleError> {
    store::delete_naming(connection, person.0).await?;
    Ok(())
}
