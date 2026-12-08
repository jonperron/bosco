//! The `refresh` job: queues the feed's next refresh an hour later, then fetches the feed and
//! stores what came. Each feed has one live chain of jobs, numbered by the feed's `generation`:
//! a job runs only when its generation is the feed's or newer, and moves the feed one past it,
//! so a "refresh now", a pause or a retry leaves at most one chain running, and a failed run
//! still leaves its next one queued. The feed's `scheduled_generation` records the newest
//! successor queued, so a generation queues its successor once, even when retried or twinned.
//! A paused feed's queued run does nothing; resuming starts a new chain. The job data holds ids
//! and the generation only.

use std::time::Duration;

use bosco_contract::{
    ContractError, CoreContract, FeedValidators, ManagerHold, ModuleDatabase, ModuleError,
};
use serde_json::{Map, Value, json};
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

use crate::store;

pub const REFRESH: &str = "refresh";
/// The wait between two refreshes of a feed.
pub const REFRESH_EVERY: Duration = Duration::from_secs(3600);

pub fn data(feed: Uuid, generation: i64) -> Map<String, Value> {
    let value = json!({ "feedId": feed.to_string(), "generation": generation });
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

fn parsed(data: &Map<String, Value>) -> Result<(Uuid, i64), ModuleError> {
    let feed = data
        .get("feedId")
        .and_then(Value::as_str)
        .and_then(|text| Uuid::parse_str(text).ok());
    let generation = data.get("generation").and_then(Value::as_i64);
    match (feed, generation) {
        (Some(feed), Some(generation)) => Ok((feed, generation)),
        _ => Err(ModuleError::Other(
            "job data has no feedId or generation".into(),
        )),
    }
}

/// A module transaction, its lock and statement waits bounded.
pub async fn begin(db: &ModuleDatabase) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    let mut tx = db.pool().begin().await?;
    for bound in [
        "set local lock_timeout = '5s'",
        "set local statement_timeout = '10s'",
    ] {
        sqlx::query(bound).execute(&mut *tx).await?;
    }
    Ok(tx)
}

/// Runs `refresh` for the feed `data` names, as the manager who queued it.
pub async fn run(
    name: &str,
    data: &Map<String, Value>,
    core: &CoreContract,
    db: &ModuleDatabase,
) -> Result<(), ModuleError> {
    if name != REFRESH {
        return Err(ModuleError::NoHandler);
    }
    let (feed, generation) = parsed(data)?;
    let manager = core.manager_id().0;
    // Read without a lock: the fetch takes up to the core's timeout, no row waits for it.
    let found = sqlx::query(
        "select url, etag, last_modified, paused, generation from feed \
         where id = $1 and manager_id = $2",
    )
    .bind(feed)
    .bind(manager)
    .fetch_optional(db.pool())
    .await?;
    // Gone or another manager's: nothing to do.
    let Some(row) = found else {
        return Ok(());
    };
    let current: i64 = row.try_get("generation")?;
    if row.try_get::<bool, _>("paused")? {
        // Newer than the feed: queued by a resume that has not committed yet (the core commits
        // the job first). Fail, so the retry sees the resume; else the feed stays paused.
        return match generation > current {
            true => Err(ModuleError::Other(
                "refresh queued before its resume".into(),
            )),
            false => Ok(()),
        };
    }
    // Retired by a later refresh now, pause or run.
    if generation < current {
        return Ok(());
    }
    let next = generation.saturating_add(1);
    // The next run first, so no failure of this one ends the chain. Once per generation: the
    // row lock makes a retry of this run, or a twin of its generation, find it queued.
    let mut tx = begin_held(core, db).await?;
    let claimed = sqlx::query(
        "update feed set scheduled_generation = $3 \
         where id = $1 and manager_id = $2 and scheduled_generation < $3",
    )
    .bind(feed)
    .bind(manager)
    .bind(next)
    .execute(&mut *tx)
    .await?;
    if claimed.rows_affected() > 0 {
        // The job commits before `tx`: if `tx` then fails, the retry queues a twin, and the
        // twins' runs share this check, so they still queue one successor between them.
        core.enqueue_in_after(&mut tx, REFRESH, self::data(feed, next), REFRESH_EVERY)
            .await?;
    }
    tx.commit().await?;
    let url: String = row.try_get("url")?;
    let validators = FeedValidators {
        etag: row.try_get("etag")?,
        last_modified: row.try_get("last_modified")?,
    };
    let fetched = store::fetch(core, &url, &validators).await?;
    let mut tx = begin_held(core, db).await?;
    // Checked again under the row lock: a refresh now, a pause or a delete may have come.
    let still = sqlx::query(
        "select 1 from feed where id = $1 and manager_id = $2 and not paused \
         and generation <= $3 for update",
    )
    .bind(feed)
    .bind(manager)
    .bind(generation)
    .fetch_optional(&mut *tx)
    .await?;
    if still.is_none() {
        return Ok(());
    }
    match &fetched {
        Ok(fetched) => store::store_fetched(&mut tx, feed, fetched).await?,
        // A pause leaves the queued next run to find the feed paused.
        Err(failure) => {
            store::store_failure(&mut tx, feed, *failure).await?;
        }
    }
    sqlx::query("update feed set generation = $2 where id = $1")
        .bind(feed)
        .bind(next)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// [`begin`], holding the core's people lock shared first, as the routes do (same lock order).
/// A held people write fails the run, which is retried.
async fn begin_held(
    core: &CoreContract,
    db: &ModuleDatabase,
) -> Result<Transaction<'static, Postgres>, ModuleError> {
    let mut tx = begin(db).await?;
    match core.hold_manager(&mut tx).await? {
        ManagerHold::Held => Ok(tx),
        ManagerHold::Gone => Err(ModuleError::Contract(ContractError::ManagerGone)),
        ManagerHold::Busy => Err(ModuleError::Contract(ContractError::PeopleWritesBusy)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_data_names_the_feed_and_its_generation_only() {
        let feed = Uuid::new_v4();
        assert_eq!(parsed(&data(feed, 7)).unwrap(), (feed, 7), "round trip");
        assert!(parsed(&Map::new()).is_err(), "missing fields");
        let mut no_generation = data(feed, 1);
        no_generation.remove("generation");
        assert!(parsed(&no_generation).is_err(), "missing generation");
    }
}
