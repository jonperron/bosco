//! Objectives (`objectives.service.ts`, `objectives.gdpr.ts`, the objective tables of
//! `schema.ts`) of the people a manager manages. They follow the person: whoever manages them
//! now reads and changes them, and nobody else. Nothing in them is sealed; progress stays on the
//! objective and nothing sums it. Days travel as `YYYY-MM-DD` text, as Drizzle's string mode.

use bosco_contract::{CoreContract, PersonId};
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgExecutor, PgPool, Row};
use uuid::Uuid;

use crate::errors::{
    CareerError, ITEM_NOT_FOUND, OBJECTIVE_NOT_FOUND, ONE_ON_ONE_NOT_FOUND,
    ONE_ON_ONE_NOT_LINKABLE, PERSON_NOT_MANAGED, TOO_MANY_KEY_RESULTS,
};
use crate::hold::begin_for_person;
use crate::objectives_routes::{KeyResultResponse, ObjectiveResponse};
use crate::one_on_ones::{self, is_active, managed_since};

pub const KEY_RESULTS_MAX: i64 = 20;
pub const STATUSES: [&str; 4] = ["on_track", "at_risk", "done", "carried_over"];

/// `done` and `carried_over` close an objective.
fn closes(status: &str) -> bool {
    matches!(status, "done" | "carried_over")
}

macro_rules! objective_columns {
    () => {
        "id, person_id, year, title, due_on::text as due_on, set_on::text as set_on, \
         closed_on::text as closed_on, status, progress, updated_at"
    };
}

fn objective(row: &PgRow) -> Result<ObjectiveResponse, sqlx::Error> {
    Ok(ObjectiveResponse {
        id: row.try_get("id")?,
        person_id: row.try_get("person_id")?,
        year: row.try_get("year")?,
        title: row.try_get("title")?,
        due_on: row.try_get("due_on")?,
        set_on: row.try_get("set_on")?,
        closed_on: row.try_get("closed_on")?,
        status: row.try_get("status")?,
        progress: row.try_get("progress")?,
        key_results: Vec::new(),
        one_on_one_ids: Vec::new(),
        updated_at: bosco_contract::JsTime(row.try_get("updated_at")?),
    })
}

/// A new objective, as the create body gives it.
pub struct NewObjective {
    pub year: i32,
    pub title: String,
    pub due_on: Option<String>,
    pub status: &'static str,
    pub progress: i32,
}

/// Only the fields given change; `due_on: Some(None)` clears the day.
#[derive(Default)]
pub struct ObjectiveChanges {
    pub year: Option<i32>,
    pub title: Option<String>,
    pub due_on: Option<Option<String>>,
    pub status: Option<&'static str>,
    pub progress: Option<i32>,
}

pub(crate) async fn needs_managed(core: &CoreContract, person: Uuid) -> Result<(), CareerError> {
    match core.find_person(PersonId(person)).await? {
        Some(_) => Ok(()),
        None => Err(PERSON_NOT_MANAGED),
    }
}

/// The person's objectives for the year, oldest first.
pub async fn list(
    core: &CoreContract,
    db: &PgPool,
    person: Uuid,
    year: i32,
) -> Result<Vec<ObjectiveResponse>, CareerError> {
    needs_managed(core, person).await?;
    Ok(load(db, person, Some(year)).await?)
}

pub async fn create(
    core: &CoreContract,
    db: &PgPool,
    person: Uuid,
    body: NewObjective,
) -> Result<ObjectiveResponse, CareerError> {
    let mut tx = begin_for_person(core, db, person).await?;
    // The database's day, as set_on's default.
    let row = sqlx::query(concat!(
        "insert into objective (id, person_id, year, title, due_on, status, progress, \
         closed_on) values ($1, $2, $3, $4, $5::date, $6, $7, \
         case when $8 then current_date end) returning ",
        objective_columns!()
    ))
    .bind(Uuid::new_v4())
    .bind(person)
    .bind(body.year)
    .bind(&body.title)
    .bind(&body.due_on)
    .bind(body.status)
    .bind(body.progress)
    .bind(closes(body.status))
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(objective(&row)?)
}

/// The objective's person if the caller manages them now; 404 otherwise.
async fn access(core: &CoreContract, db: &PgPool, id: Uuid) -> Result<Uuid, CareerError> {
    let person: Option<Uuid> = sqlx::query_scalar("select person_id from objective where id = $1")
        .bind(id)
        .fetch_optional(db)
        .await?;
    let person = person.ok_or(OBJECTIVE_NOT_FOUND)?;
    match core.find_person(PersonId(person)).await? {
        Some(_) => Ok(person),
        None => Err(OBJECTIVE_NOT_FOUND),
    }
}

pub async fn update(
    core: &CoreContract,
    db: &PgPool,
    id: Uuid,
    changes: ObjectiveChanges,
) -> Result<(), CareerError> {
    access(core, db, id).await?;
    // Done to carried over (or back) keeps the day it first closed.
    sqlx::query(
        "update objective set updated_at = now(), year = coalesce($2, year), \
         title = coalesce($3, title), \
         due_on = case when $4 then $5::date else due_on end, \
         progress = coalesce($6, progress), status = coalesce($7, status), \
         closed_on = case when $7::text is null then closed_on \
           when $8 then coalesce(closed_on, current_date) end \
         where id = $1",
    )
    .bind(id)
    .bind(changes.year)
    .bind(&changes.title)
    .bind(changes.due_on.is_some())
    .bind(changes.due_on.flatten())
    .bind(changes.progress)
    .bind(changes.status)
    .bind(changes.status.is_some_and(closes))
    .execute(db)
    .await?;
    Ok(())
}

pub async fn add_key_result(
    core: &CoreContract,
    db: &PgPool,
    id: Uuid,
    text: String,
) -> Result<KeyResultResponse, CareerError> {
    access(core, db, id).await?;
    let result = Uuid::new_v4();
    let mut tx = db.begin().await?;
    // Serialises concurrent adds on the objective, so the cap and positions hold.
    sqlx::query("select id from objective where id = $1 for update")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let used = sqlx::query(
        "select count(*) as items, max(position) as last from objective_key_result \
         where objective_id = $1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    let items: i64 = used.try_get("items")?;
    if items >= KEY_RESULTS_MAX {
        return Err(TOO_MANY_KEY_RESULTS);
    }
    let last: Option<i32> = used.try_get("last")?;
    sqlx::query(
        "insert into objective_key_result (id, objective_id, position, text) \
         values ($1, $2, $3, $4)",
    )
    .bind(result)
    .bind(id)
    .bind(last.map_or(0, |last| last.saturating_add(1)))
    .bind(&text)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(KeyResultResponse { id: result, text })
}

pub async fn update_key_result(
    core: &CoreContract,
    db: &PgPool,
    id: Uuid,
    result: Uuid,
    text: String,
) -> Result<(), CareerError> {
    access(core, db, id).await?;
    let changed = sqlx::query(
        "update objective_key_result set text = $3, updated_at = now() \
         where id = $1 and objective_id = $2",
    )
    .bind(result)
    .bind(id)
    .bind(text)
    .execute(db)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(ITEM_NOT_FOUND);
    }
    Ok(())
}

pub async fn remove_key_result(
    core: &CoreContract,
    db: &PgPool,
    id: Uuid,
    result: Uuid,
) -> Result<(), CareerError> {
    access(core, db, id).await?;
    let removed =
        sqlx::query("delete from objective_key_result where id = $1 and objective_id = $2")
            .bind(result)
            .bind(id)
            .execute(db)
            .await?;
    if removed.rows_affected() == 0 {
        return Err(ITEM_NOT_FOUND);
    }
    Ok(())
}

/// Links an active 1:1 of the caller with the same person; linking twice changes nothing.
pub async fn link(
    core: &CoreContract,
    db: &PgPool,
    id: Uuid,
    one_on_one: Uuid,
) -> Result<(), CareerError> {
    let person = access(core, db, id).await?;
    let mut tx = db.begin().await?;
    // Shared lock: a handover's archive waits until the link is in.
    let meeting = one_on_ones::find_shared(&mut *tx, one_on_one).await?;
    let me = core.manager_id();
    let meeting = match meeting {
        Some(meeting) if meeting.manager_id == me.0 => meeting,
        _ => return Err(ONE_ON_ONE_NOT_FOUND),
    };
    // Same rule as a 1:1 write: written during the current attachment and not archived.
    let since = managed_since(core, meeting.person_id).await?;
    if meeting.person_id != person || !is_active(&meeting, me, since) {
        return Err(ONE_ON_ONE_NOT_LINKABLE);
    }
    sqlx::query(
        "insert into objective_one_on_one (id, objective_id, one_on_one_id) values ($1, $2, $3) \
         on conflict do nothing",
    )
    .bind(Uuid::new_v4())
    .bind(id)
    .bind(one_on_one)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn unlink(
    core: &CoreContract,
    db: &PgPool,
    id: Uuid,
    one_on_one: Uuid,
) -> Result<(), CareerError> {
    access(core, db, id).await?;
    let removed = sqlx::query(
        "delete from objective_one_on_one where objective_id = $1 and one_on_one_id = $2",
    )
    .bind(id)
    .bind(one_on_one)
    .execute(db)
    .await?;
    if removed.rows_affected() == 0 {
        return Err(ITEM_NOT_FOUND);
    }
    Ok(())
}

/// The person's objectives, oldest first: one year, or every year when none is given.
pub async fn load(
    db: impl PgExecutor<'_> + Copy,
    person: Uuid,
    year: Option<i32>,
) -> Result<Vec<ObjectiveResponse>, sqlx::Error> {
    let rows = sqlx::query(concat!(
        "select ",
        objective_columns!(),
        " from objective where person_id = $1 and ($2::int is null or year = $2) \
         order by created_at, id"
    ))
    .bind(person)
    .bind(year)
    .fetch_all(db)
    .await?;
    let mut objectives = rows.iter().map(objective).collect::<Result<Vec<_>, _>>()?;
    if objectives.is_empty() {
        return Ok(objectives);
    }
    let ids: Vec<Uuid> = objectives.iter().map(|objective| objective.id).collect();
    let results = sqlx::query(
        "select id, objective_id, text from objective_key_result \
         where objective_id = any($1) order by position, id",
    )
    .bind(&ids)
    .fetch_all(db)
    .await?;
    let links = sqlx::query(
        "select objective_id, one_on_one_id from objective_one_on_one \
         where objective_id = any($1) order by created_at, id",
    )
    .bind(&ids)
    .fetch_all(db)
    .await?;
    for objective in &mut objectives {
        for result in &results {
            if result.try_get::<Uuid, _>("objective_id")? == objective.id {
                objective.key_results.push(KeyResultResponse {
                    id: result.try_get("id")?,
                    text: result.try_get("text")?,
                });
            }
        }
        for link in &links {
            if link.try_get::<Uuid, _>("objective_id")? == objective.id {
                objective
                    .one_on_one_ids
                    .push(link.try_get("one_on_one_id")?);
            }
        }
    }
    Ok(objectives)
}

/// Deletes the person's objectives; their key results and links cascade. Idempotent.
pub async fn erase(person: PersonId, connection: &mut PgConnection) -> Result<(), sqlx::Error> {
    sqlx::query("delete from objective where person_id = $1")
        .bind(person.0)
        .execute(connection)
        .await?;
    Ok(())
}
