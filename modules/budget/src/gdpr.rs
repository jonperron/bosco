//! The GDPR export: a manager exporting themselves gets the budget rows they wrote (by
//! `manager_id`, as the erasure deletes them). Nobody else gets a section: no row names a person.

use bosco_contract::{CoreContract, ModuleDatabase, ModuleError, PersonId};
use serde::Serialize;
use serde_json::Value;
use sqlx::Row;

use crate::{expenses, licences, positions};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ExportedAllocation {
    team_id: String,
    year: i32,
    line: String,
    allocated_cents: i64,
}

/// `None` unless the person is the exporting manager.
pub async fn export(
    person: PersonId,
    core: &CoreContract,
    db: &ModuleDatabase,
) -> Result<Option<Value>, ModuleError> {
    if person != core.manager_id() {
        return Ok(None);
    }
    // One snapshot: the four lines agree with each other.
    let mut snapshot = db.pool().begin().await?;
    sqlx::query("set transaction isolation level repeatable read, read only")
        .execute(&mut *snapshot)
        .await?;
    let allocations = sqlx::query(
        "select team_id, year, line, allocated_cents from allocation \
         where manager_id = $1 order by team_id, year, line",
    )
    .bind(person.0)
    .fetch_all(&mut *snapshot)
    .await?
    .iter()
    .map(|row| {
        Ok(ExportedAllocation {
            team_id: row.try_get::<uuid::Uuid, _>("team_id")?.to_string(),
            year: row.try_get("year")?,
            line: row.try_get("line")?,
            allocated_cents: row.try_get("allocated_cents")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;
    let positions = sqlx::query(
        "select id, team_id, title, starts_on, yearly_cost_cents, state from position \
         where manager_id = $1 order by team_id, starts_on, id",
    )
    .bind(person.0)
    .fetch_all(&mut *snapshot)
    .await?
    .iter()
    .map(|row| positions::row(row).map(|found| positions::view(&found)))
    .collect::<Result<Vec<_>, sqlx::Error>>()?;
    let licences = sqlx::query(
        "select id, team_id, year, name, vendor, seats, unit_cost_cents, billing, renews_on \
         from licence where manager_id = $1 order by team_id, year, name, id",
    )
    .bind(person.0)
    .fetch_all(&mut *snapshot)
    .await?
    .iter()
    .map(|row| licences::row(row).map(|found| licences::view(&found)))
    .collect::<Result<Vec<_>, sqlx::Error>>()?;
    let expenses = sqlx::query(
        "select id, team_id, spent_on, label, category, amount_cents from expense \
         where manager_id = $1 order by team_id, spent_on, id",
    )
    .bind(person.0)
    .fetch_all(&mut *snapshot)
    .await?
    .iter()
    .map(|row| expenses::row(row).map(|found| expenses::view(&found)))
    .collect::<Result<Vec<_>, sqlx::Error>>()?;
    snapshot.commit().await?;
    Ok(Some(serde_json::json!({
        "allocations": allocations,
        "positions": positions,
        "licences": licences,
        "expenses": expenses,
    })))
}
