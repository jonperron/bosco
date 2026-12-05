//! The task table, in the module's schema (the module role's search path resolves `task`).
//! Every query names the author: a manager never reads or changes another manager's task.
//! Dates travel as `YYYY-MM-DD` text and times as `HH:MM`, as the manager entered them.

use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgExecutor, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::body::{Schedule, TaskChanges};

/// A stored task.
#[derive(Debug, Clone)]
pub struct TaskRow {
    pub id: Uuid,
    pub person_id: Option<Uuid>,
    pub title: String,
    pub notes: String,
    pub schedule: Schedule,
    pub done_at: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
}

macro_rules! columns {
    () => {
        "id, person_id, title, notes, due_date::text as due_date, \
         to_char(start_time, 'HH24:MI') as start_time, duration_minutes, done_at, created_at"
    };
}

fn task(row: &PgRow) -> Result<TaskRow, sqlx::Error> {
    Ok(TaskRow {
        id: row.try_get("id")?,
        person_id: row.try_get("person_id")?,
        title: row.try_get("title")?,
        notes: row.try_get("notes")?,
        schedule: Schedule {
            due_date: row.try_get("due_date")?,
            start_time: row.try_get("start_time")?,
            duration_minutes: row.try_get("duration_minutes")?,
        },
        done_at: row.try_get("done_at")?,
        created_at: row.try_get("created_at")?,
    })
}

/// The author's tasks due from `from` to `to`, both included, by day then time.
pub async fn dated(
    db: impl PgExecutor<'_>,
    author: Uuid,
    from: &str,
    to: &str,
) -> Result<Vec<TaskRow>, sqlx::Error> {
    let rows = sqlx::query(concat!(
        "select ",
        columns!(),
        " from task where author_manager_id = $1 \
         and due_date between $2::date and $3::date \
         order by due_date, start_time nulls first, created_at, id"
    ))
    .bind(author)
    .bind(from)
    .bind(to)
    .fetch_all(db)
    .await?;
    rows.iter().map(task).collect()
}

/// The author's undated tasks, open ones first, oldest first.
pub async fn undated(db: impl PgExecutor<'_>, author: Uuid) -> Result<Vec<TaskRow>, sqlx::Error> {
    let rows = sqlx::query(concat!(
        "select ",
        columns!(),
        " from task where author_manager_id = $1 and due_date is null \
         order by done_at is not null, created_at, id"
    ))
    .bind(author)
    .fetch_all(db)
    .await?;
    rows.iter().map(task).collect()
}

/// The author's task, locked for a change; `None` for any other task.
pub async fn lock(
    db: &mut PgConnection,
    author: Uuid,
    id: Uuid,
) -> Result<Option<TaskRow>, sqlx::Error> {
    let row = sqlx::query(concat!(
        "select ",
        columns!(),
        " from task where id = $1 and author_manager_id = $2 for update"
    ))
    .bind(id)
    .bind(author)
    .fetch_optional(db)
    .await?;
    row.as_ref().map(task).transpose()
}

/// Inserts a task for `author`; `changes` carries a title (checked by the caller).
pub async fn insert(
    db: &mut PgConnection,
    author: Uuid,
    changes: &TaskChanges,
    schedule: &Schedule,
) -> Result<TaskRow, sqlx::Error> {
    let row = sqlx::query(concat!(
        "insert into task (id, author_manager_id, person_id, title, notes, due_date, start_time, \
         duration_minutes, done_at) \
         values ($1, $2, $3, $4, $5, $6::date, $7::time, $8, case when $9 then now() end) \
         returning ",
        columns!()
    ))
    .bind(Uuid::new_v4())
    .bind(author)
    .bind(changes.person_id.flatten())
    .bind(changes.title.as_deref().unwrap_or_default())
    .bind(changes.notes.as_deref().unwrap_or_default())
    .bind(&schedule.due_date)
    .bind(&schedule.start_time)
    .bind(schedule.duration_minutes)
    .bind(changes.done.unwrap_or(false))
    .fetch_one(db)
    .await?;
    task(&row)
}

/// Writes `changes` over the locked `current` task; done keeps its first time while it stays
/// done.
pub async fn update(
    db: &mut PgConnection,
    current: &TaskRow,
    changes: &TaskChanges,
    schedule: &Schedule,
) -> Result<TaskRow, sqlx::Error> {
    let done = changes.done.unwrap_or(current.done_at.is_some());
    let row = sqlx::query(concat!(
        "update task set person_id = $2, title = $3, notes = $4, due_date = $5::date, \
         start_time = $6::time, duration_minutes = $7, \
         done_at = case when $8 then coalesce(done_at, now()) end \
         where id = $1 returning ",
        columns!()
    ))
    .bind(current.id)
    .bind(changes.person_id.unwrap_or(current.person_id))
    .bind(changes.title.as_ref().unwrap_or(&current.title))
    .bind(changes.notes.as_ref().unwrap_or(&current.notes))
    .bind(&schedule.due_date)
    .bind(&schedule.start_time)
    .bind(schedule.duration_minutes)
    .bind(done)
    .fetch_one(db)
    .await?;
    task(&row)
}

/// Deletes the author's task; false when there is none.
pub async fn delete(db: impl PgExecutor<'_>, author: Uuid, id: Uuid) -> Result<bool, sqlx::Error> {
    let deleted = sqlx::query("delete from task where id = $1 and author_manager_id = $2")
        .bind(id)
        .bind(author)
        .execute(db)
        .await?;
    Ok(deleted.rows_affected() > 0)
}

/// The author's tasks linked to `person`, oldest first (the GDPR export).
pub async fn about(
    db: impl PgExecutor<'_>,
    author: Uuid,
    person: Uuid,
) -> Result<Vec<TaskRow>, sqlx::Error> {
    let rows = sqlx::query(concat!(
        "select ",
        columns!(),
        " from task where author_manager_id = $1 and person_id = $2 \
         order by created_at, id"
    ))
    .bind(author)
    .bind(person)
    .fetch_all(db)
    .await?;
    rows.iter().map(task).collect()
}

/// Every task linked to `person` and every task they wrote as a manager. Idempotent.
pub async fn delete_naming(db: impl PgExecutor<'_>, person: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("delete from task where person_id = $1 or author_manager_id = $1")
        .bind(person)
        .execute(db)
        .await?;
    Ok(())
}

/// Done tasks finished before `older_than` (the retention purge); how many went.
pub async fn purge_done(
    db: impl PgExecutor<'_>,
    older_than: OffsetDateTime,
) -> Result<u64, sqlx::Error> {
    let purged = sqlx::query("delete from task where done_at < $1")
        .bind(older_than)
        .execute(db)
        .await?;
    Ok(purged.rows_affected())
}
