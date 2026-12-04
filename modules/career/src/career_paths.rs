//! Career paths (`career-paths.service.ts`, `career-paths.schema.ts`), shared by every manager of
//! the install: any manager reads and edits them. Each write records its author and time on the
//! row it changes and on the path, so the path names the last change anywhere in it. Writes to
//! one path queue on its row lock, bounded by [`PATH_LOCK_SECONDS`].

use bosco_contract::{CoreContract, JsTime, ManagerHold};
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Postgres, Row, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::career_paths_dto::{
    CareerCellResponse, CareerCompetencyResponse, CareerLevelResponse, CareerPathResponse,
    CareerPathSummaryResponse,
};
use crate::errors::{
    CELL_NOT_FOUND, COMPETENCY_IN_USE, COMPETENCY_NOT_FOUND, CareerError, LEVEL_IN_USE,
    LEVEL_NOT_FOUND, MANAGER_GONE, ORDER_CHANGED, PATH_IN_USE, PATH_NOT_FOUND,
    TOO_MANY_COMPETENCIES, TOO_MANY_LEVELS, TOO_MANY_PATHS, sql_state,
};

/// Bounds what one install, and one path read, can hold.
pub const PATHS_MAX: i64 = 200;
pub const LEVELS_MAX: usize = 20;
pub const COMPETENCIES_MAX: usize = 100;

/// Levels and competencies: ordered rows of one path.
#[derive(Clone, Copy)]
pub enum Kind {
    Levels,
    Competencies,
}

/// A static query naming the kind's table: `kind_sql!(kind, "before ", " after")`.
macro_rules! kind_sql {
    ($kind:expr, $before:literal, $after:literal) => {
        match $kind {
            Kind::Levels => concat!($before, "career_level", $after),
            Kind::Competencies => concat!($before, "career_competency", $after),
        }
    };
}

impl Kind {
    fn max(self) -> usize {
        match self {
            Self::Levels => LEVELS_MAX,
            Self::Competencies => COMPETENCIES_MAX,
        }
    }

    fn full(self) -> CareerError {
        match self {
            Self::Levels => TOO_MANY_LEVELS,
            Self::Competencies => TOO_MANY_COMPETENCIES,
        }
    }

    fn missing(self) -> CareerError {
        match self {
            Self::Levels => LEVEL_NOT_FOUND,
            Self::Competencies => COMPETENCY_NOT_FOUND,
        }
    }

    fn in_use(self) -> CareerError {
        match self {
            Self::Levels => LEVEL_IN_USE,
            Self::Competencies => COMPETENCY_IN_USE,
        }
    }
}

/// Placements, assessments, skills and training items reference rows without cascade.
fn in_use(error: sqlx::Error, refusal: CareerError) -> CareerError {
    if sql_state(&error).as_deref() == Some("23503") {
        refusal
    } else {
        error.into()
    }
}

fn edited(row: &PgRow) -> Result<(Option<Uuid>, JsTime), sqlx::Error> {
    let at: OffsetDateTime = row.try_get("edited_at")?;
    Ok((row.try_get("edited_by")?, JsTime(at)))
}

fn level(row: &PgRow) -> Result<CareerLevelResponse, sqlx::Error> {
    let (edited_by, edited_at) = edited(row)?;
    Ok(CareerLevelResponse {
        edited_by,
        edited_at,
        id: row.try_get("id")?,
        name: row.try_get("name")?,
    })
}

fn competency(row: &PgRow) -> Result<CareerCompetencyResponse, sqlx::Error> {
    let (edited_by, edited_at) = edited(row)?;
    Ok(CareerCompetencyResponse {
        edited_by,
        edited_at,
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        hint: row.try_get("hint")?,
    })
}

fn cell(row: &PgRow) -> Result<CareerCellResponse, sqlx::Error> {
    let (edited_by, edited_at) = edited(row)?;
    Ok(CareerCellResponse {
        edited_by,
        edited_at,
        level_id: row.try_get("level_id")?,
        competency_id: row.try_get("competency_id")?,
        expected_level: row.try_get("expected_level")?,
        description: row.try_get("description")?,
    })
}

/// Every path, by name.
pub async fn list(db: &PgPool) -> Result<Vec<CareerPathSummaryResponse>, CareerError> {
    let rows = sqlx::query(
        "select p.id, p.name, p.edited_by, p.edited_at, count(l.id) as level_count \
         from career_path p left join career_level l on l.path_id = p.id \
         group by p.id order by p.name, p.id",
    )
    .fetch_all(db)
    .await?;
    let summary = |row: &PgRow| -> Result<CareerPathSummaryResponse, sqlx::Error> {
        let (edited_by, edited_at) = edited(row)?;
        Ok(CareerPathSummaryResponse {
            edited_by,
            edited_at,
            id: row.try_get("id")?,
            name: row.try_get("name")?,
            level_count: row.try_get("level_count")?,
        })
    };
    Ok(rows.iter().map(summary).collect::<Result<_, _>>()?)
}

pub async fn create(
    core: &CoreContract,
    db: &PgPool,
    name: &str,
) -> Result<CareerPathResponse, CareerError> {
    // shortcut: concurrent creates can pass the cap by a few rows; lock a counter if it matters.
    let paths: i64 = sqlx::query_scalar("select count(*) from career_path")
        .fetch_one(db)
        .await?;
    if paths >= PATHS_MAX {
        return Err(TOO_MANY_PATHS);
    }
    let mut tx = begin_as_manager(core, db).await?;
    let row = sqlx::query(
        "insert into career_path (id, name, edited_by, edited_at, updated_at) \
         values ($1, $2, $3, now(), now()) returning id, name, edited_by, edited_at",
    )
    .bind(Uuid::new_v4())
    .bind(name)
    .bind(core.manager_id().0)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    let (edited_by, edited_at) = edited(&row)?;
    Ok(CareerPathResponse {
        edited_by,
        edited_at,
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        levels: Vec::new(),
        competencies: Vec::new(),
        cells: Vec::new(),
    })
}

pub async fn read(db: &PgPool, path: Uuid) -> Result<CareerPathResponse, CareerError> {
    let found = sqlx::query("select id, name, edited_by, edited_at from career_path where id = $1")
        .bind(path)
        .fetch_optional(db)
        .await?;
    let found = found.ok_or(PATH_NOT_FOUND)?;
    let levels = sqlx::query(
        "select id, name, edited_by, edited_at from career_level where path_id = $1 \
         order by position, id",
    )
    .bind(path)
    .fetch_all(db)
    .await?;
    let competencies = sqlx::query(
        "select id, name, hint, edited_by, edited_at from career_competency \
         where path_id = $1 order by position, id",
    )
    .bind(path)
    .fetch_all(db)
    .await?;
    let cells = sqlx::query(
        "select e.level_id, e.competency_id, e.expected_level, e.description, e.edited_by, \
         e.edited_at from career_expectation e join career_level l on l.id = e.level_id \
         where l.path_id = $1",
    )
    .bind(path)
    .fetch_all(db)
    .await?;
    let (edited_by, edited_at) = edited(&found)?;
    Ok(CareerPathResponse {
        edited_by,
        edited_at,
        id: found.try_get("id")?,
        name: found.try_get("name")?,
        levels: levels.iter().map(level).collect::<Result<_, _>>()?,
        competencies: competencies
            .iter()
            .map(competency)
            .collect::<Result<_, _>>()?,
        cells: cells.iter().map(cell).collect::<Result<_, _>>()?,
    })
}

/// Opens a write transaction that records the manager: their erasure waits for it to end, and
/// once they are erased it is refused ([`MANAGER_GONE`]), so no row names them afterwards.
/// Taken before any path row lock, as the erasure takes it before its career step.
async fn begin_as_manager(
    core: &CoreContract,
    db: &PgPool,
) -> Result<Transaction<'static, Postgres>, CareerError> {
    let mut tx = db.begin().await?;
    // Bounds every lock wait of the transaction: a stuck writer must not hang the others.
    sqlx::query(LOCK_TIMEOUT).execute(&mut *tx).await?;
    match core.hold_manager(&mut tx).await? {
        ManagerHold::Held => Ok(tx),
        ManagerHold::Gone => Err(MANAGER_GONE),
        ManagerHold::Busy => Err(CareerError::PathBusy),
    }
}

/// Opens a transaction holding the path's row lock, with the change recorded on the path; 404
/// when missing, [`CareerError::PathBusy`] when another write holds it too long.
async fn lock_path(
    core: &CoreContract,
    db: &PgPool,
    path: Uuid,
) -> Result<Transaction<'static, Postgres>, CareerError> {
    let mut tx = begin_as_manager(core, db).await?;
    let locked = sqlx::query("select id from career_path where id = $1 for update")
        .bind(path)
        .fetch_optional(&mut *tx)
        .await;
    let locked = match locked {
        Err(error) if sql_state(&error).as_deref() == Some("55P03") => {
            return Err(CareerError::PathBusy);
        }
        other => other?,
    };
    if locked.is_none() {
        return Err(PATH_NOT_FOUND);
    }
    sqlx::query(
        "update career_path set edited_by = $2, edited_at = now(), updated_at = now() \
         where id = $1",
    )
    .bind(path)
    .bind(core.manager_id().0)
    .execute(&mut *tx)
    .await?;
    Ok(tx)
}

/// `set local lock_timeout` at [`PATH_LOCK_SECONDS`]; a unit test keeps the two in step.
const LOCK_TIMEOUT: &str = "set local lock_timeout = '5s'";

pub async fn rename(
    core: &CoreContract,
    db: &PgPool,
    path: Uuid,
    name: &str,
) -> Result<(), CareerError> {
    let mut tx = lock_path(core, db, path).await?;
    sqlx::query("update career_path set name = $2 where id = $1")
        .bind(path)
        .bind(name)
        .execute(&mut *tx)
        .await?;
    Ok(tx.commit().await?)
}

/// Removes the path with its levels, competencies and cells; 409 while people use it.
pub async fn remove(core: &CoreContract, db: &PgPool, path: Uuid) -> Result<(), CareerError> {
    let mut tx = lock_path(core, db, path).await?;
    sqlx::query("delete from career_path where id = $1")
        .bind(path)
        .execute(&mut *tx)
        .await
        .map_err(|error| in_use(error, PATH_IN_USE))?;
    tx.commit()
        .await
        .map_err(|error| in_use(error, PATH_IN_USE))
}

async fn in_path(
    connection: &mut PgConnection,
    kind: Kind,
    path: Uuid,
    id: Uuid,
) -> Result<(), CareerError> {
    let query = kind_sql!(kind, "select id from ", " where id = $1 and path_id = $2");
    let found = sqlx::query(query)
        .bind(id)
        .bind(path)
        .fetch_optional(connection)
        .await?;
    found.map(|_| ()).ok_or_else(|| kind.missing())
}

/// Locks the path for an added row of `kind`: the transaction and the row's position, after
/// the others; 409 when the path holds the most.
async fn open_slot(
    core: &CoreContract,
    db: &PgPool,
    kind: Kind,
    path: Uuid,
) -> Result<(Transaction<'static, Postgres>, i32), CareerError> {
    let mut tx = lock_path(core, db, path).await?;
    let stats = sqlx::query(kind_sql!(
        kind,
        "select count(*) as n, max(position) as last from ",
        " where path_id = $1"
    ))
    .bind(path)
    .fetch_one(&mut *tx)
    .await?;
    let count: i64 = stats.try_get("n")?;
    if usize::try_from(count).unwrap_or(usize::MAX) >= kind.max() {
        return Err(kind.full());
    }
    let position = stats
        .try_get::<Option<i32>, _>("last")?
        .map_or(0, |last| last + 1);
    Ok((tx, position))
}

/// Adds the level as the highest.
pub async fn add_level(
    core: &CoreContract,
    db: &PgPool,
    path: Uuid,
    name: &str,
) -> Result<CareerLevelResponse, CareerError> {
    let (mut tx, position) = open_slot(core, db, Kind::Levels, path).await?;
    let row = sqlx::query(
        "insert into career_level (id, path_id, position, name, edited_by, edited_at, \
         updated_at) values ($1, $2, $3, $4, $5, now(), now()) \
         returning id, name, edited_by, edited_at",
    )
    .bind(Uuid::new_v4())
    .bind(path)
    .bind(position)
    .bind(name)
    .bind(core.manager_id().0)
    .fetch_one(&mut *tx)
    .await?;
    let added = level(&row)?;
    tx.commit().await?;
    Ok(added)
}

/// Adds the competency at the end.
pub async fn add_competency(
    core: &CoreContract,
    db: &PgPool,
    path: Uuid,
    name: &str,
    hint: &str,
) -> Result<CareerCompetencyResponse, CareerError> {
    let (mut tx, position) = open_slot(core, db, Kind::Competencies, path).await?;
    let row = sqlx::query(
        "insert into career_competency (id, path_id, position, name, hint, edited_by, \
         edited_at, updated_at) values ($1, $2, $3, $4, $5, $6, now(), now()) \
         returning id, name, hint, edited_by, edited_at",
    )
    .bind(Uuid::new_v4())
    .bind(path)
    .bind(position)
    .bind(name)
    .bind(hint)
    .bind(core.manager_id().0)
    .fetch_one(&mut *tx)
    .await?;
    let added = competency(&row)?;
    tx.commit().await?;
    Ok(added)
}

/// Renames the level or competency; a competency's hint is replaced too.
pub async fn change(
    core: &CoreContract,
    db: &PgPool,
    kind: Kind,
    (path, id): (Uuid, Uuid),
    name: &str,
    hint: &str,
) -> Result<(), CareerError> {
    let mut tx = lock_path(core, db, path).await?;
    let changed = match kind {
        Kind::Levels => sqlx::query(
            "update career_level set name = $3, edited_by = $4, edited_at = now(), \
             updated_at = now() where id = $1 and path_id = $2 returning id",
        ),
        Kind::Competencies => sqlx::query(
            "update career_competency set name = $3, edited_by = $4, hint = $5, \
             edited_at = now(), updated_at = now() where id = $1 and path_id = $2 returning id",
        ),
    }
    .bind(id)
    .bind(path)
    .bind(name)
    .bind(core.manager_id().0);
    // Binds are positional: the competency's hint is $5, after the shared four.
    let changed = match kind {
        Kind::Levels => changed,
        Kind::Competencies => changed.bind(hint),
    }
    .fetch_optional(&mut *tx)
    .await?;
    if changed.is_none() {
        return Err(kind.missing());
    }
    Ok(tx.commit().await?)
}

/// Sets the order; 409 unless `ids` is every row of the kind in the path once.
pub async fn reorder(
    core: &CoreContract,
    db: &PgPool,
    kind: Kind,
    path: Uuid,
    ids: &[Uuid],
) -> Result<(), CareerError> {
    let mut tx = lock_path(core, db, path).await?;
    let current: Vec<Uuid> =
        sqlx::query_scalar(kind_sql!(kind, "select id from ", " where path_id = $1"))
            .bind(path)
            .fetch_all(&mut *tx)
            .await?;
    // Ids compare parsed: two spellings of one id (letter case) are one id, listed twice.
    let distinct: std::collections::HashSet<&Uuid> = ids.iter().collect();
    if distinct.len() != current.len()
        || ids.len() != current.len()
        || !ids.iter().all(|id| current.contains(id))
    {
        return Err(ORDER_CHANGED);
    }
    let query = kind_sql!(
        kind,
        "update ",
        " set position = $3, updated_at = now() where id = $1 and path_id = $2"
    );
    for (position, id) in (0_i32..).zip(ids) {
        sqlx::query(query)
            .bind(id)
            .bind(path)
            .bind(position)
            .execute(&mut *tx)
            .await?;
    }
    Ok(tx.commit().await?)
}

/// Removes the level or competency with its cells; 409 while people use it.
pub async fn remove_ordered(
    core: &CoreContract,
    db: &PgPool,
    kind: Kind,
    path: Uuid,
    id: Uuid,
) -> Result<(), CareerError> {
    let mut tx = lock_path(core, db, path).await?;
    let query = kind_sql!(
        kind,
        "delete from ",
        " where id = $1 and path_id = $2 returning id"
    );
    let removed = sqlx::query(query)
        .bind(id)
        .bind(path)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|error| in_use(error, kind.in_use()))?;
    if removed.is_none() {
        return Err(kind.missing());
    }
    tx.commit()
        .await
        .map_err(|error| in_use(error, kind.in_use()))
}

pub async fn read_cell(
    db: &PgPool,
    path: Uuid,
    level: Uuid,
    competency: Uuid,
) -> Result<CareerCellResponse, CareerError> {
    let mut connection = db.acquire().await?;
    in_path(&mut connection, Kind::Levels, path, level).await?;
    in_path(&mut connection, Kind::Competencies, path, competency).await?;
    let found = sqlx::query(
        "select level_id, competency_id, expected_level, description, edited_by, edited_at \
         from career_expectation where level_id = $1 and competency_id = $2",
    )
    .bind(level)
    .bind(competency)
    .fetch_optional(&mut *connection)
    .await?;
    Ok(cell(&found.ok_or(CELL_NOT_FOUND)?)?)
}

/// Saves the cell, filling it in if it was empty.
pub async fn update_cell(
    core: &CoreContract,
    db: &PgPool,
    (path, level, competency): (Uuid, Uuid, Uuid),
    expected_level: i16,
    description: &str,
) -> Result<CareerCellResponse, CareerError> {
    let mut tx = lock_path(core, db, path).await?;
    in_path(&mut tx, Kind::Levels, path, level).await?;
    in_path(&mut tx, Kind::Competencies, path, competency).await?;
    let row = sqlx::query(
        "insert into career_expectation (id, level_id, competency_id, expected_level, \
         description, edited_by, edited_at, updated_at) \
         values ($1, $2, $3, $4, $5, $6, now(), now()) \
         on conflict (level_id, competency_id) do update set \
         expected_level = excluded.expected_level, description = excluded.description, \
         edited_by = excluded.edited_by, edited_at = now(), updated_at = now() \
         returning level_id, competency_id, expected_level, description, edited_by, edited_at",
    )
    .bind(Uuid::new_v4())
    .bind(level)
    .bind(competency)
    .bind(expected_level)
    .bind(description)
    .bind(core.manager_id().0)
    .fetch_one(&mut *tx)
    .await?;
    let saved = cell(&row)?;
    tx.commit().await?;
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::errors::PATH_LOCK_SECONDS;

    #[test]
    fn lock_timeout_matches_the_retry_after_seconds() {
        assert_eq!(
            LOCK_TIMEOUT,
            format!("set local lock_timeout = '{PATH_LOCK_SECONDS}s'"),
            "lock timeout and Retry-After agree"
        );
    }
}
