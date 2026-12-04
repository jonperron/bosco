//! A person's place on a career path, assessed levels and skills to grow (`growth.service.ts`).
//! Only the person's current manager reads or writes them (404 otherwise); they follow the
//! person through a manager change, since the rows name the person, not the manager. A write
//! holds the people lock ([`begin_for_person`]), so none outlives the person's erasure.

use bosco_contract::CoreContract;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use crate::career_paths::in_use;
use crate::errors::{
    ASSESSMENT_NOT_FOUND, COMPETENCY_NOT_FOUND, CareerError, LEVEL_NOT_FOUND, PATH_NOT_FOUND,
    PLACEMENT_NOT_FOUND, SKILL_NOT_FOUND,
};
use crate::growth_dto::{
    AssessmentBody, AssessmentResponse, PlacementBody, PlacementResponse, SkillBody, SkillResponse,
};
use crate::hold::begin_for_person;
use crate::objectives::needs_managed;

/// The columns of a placement response; days as `YYYY-MM-DD` text, as Drizzle's string mode.
macro_rules! placement_columns {
    () => {
        "path_id, current_level_id, target_level_id, target_date::text as target_date"
    };
}

macro_rules! assessment_columns {
    () => {
        "competency_id, self_level, manager_level, assessed_on::text as assessed_on"
    };
}

macro_rules! skill_columns {
    () => {
        "competency_id, now_level, target_level, draft"
    };
}

fn placement(row: &PgRow) -> Result<PlacementResponse, sqlx::Error> {
    Ok(PlacementResponse {
        path_id: row.try_get("path_id")?,
        current_level_id: row.try_get("current_level_id")?,
        target_level_id: row.try_get("target_level_id")?,
        target_date: row.try_get("target_date")?,
    })
}

fn assessment(row: &PgRow) -> Result<AssessmentResponse, sqlx::Error> {
    Ok(AssessmentResponse {
        self_level: row.try_get("self_level")?,
        manager_level: row.try_get("manager_level")?,
        assessed_on: row.try_get("assessed_on")?,
        competency_id: row.try_get("competency_id")?,
    })
}

fn skill(row: &PgRow) -> Result<SkillResponse, sqlx::Error> {
    Ok(SkillResponse {
        now_level: row.try_get("now_level")?,
        target_level: row.try_get("target_level")?,
        draft: row.try_get("draft")?,
        competency_id: row.try_get("competency_id")?,
    })
}

pub async fn read_placement(
    core: &CoreContract,
    db: &PgPool,
    person: Uuid,
) -> Result<PlacementResponse, CareerError> {
    needs_managed(core, person).await?;
    let query = concat!(
        "select ",
        placement_columns!(),
        " from career_placement where person_id = $1"
    );
    let row = sqlx::query(query).bind(person).fetch_optional(db).await?;
    match row {
        Some(row) => Ok(placement(&row)?),
        None => Err(PLACEMENT_NOT_FOUND),
    }
}

pub async fn set_placement(
    core: &CoreContract,
    db: &PgPool,
    person: Uuid,
    body: &PlacementBody,
) -> Result<PlacementResponse, CareerError> {
    let mut tx = begin_for_person(core, db, person).await?;
    let levels: Vec<Uuid> = [Some(body.current_level_id), body.target_level_id]
        .into_iter()
        .flatten()
        .collect();
    levels_on_path(&mut tx, body.path_id, &levels).await?;
    let saved = upsert_placement(&mut tx, person, body).await?;
    tx.commit().await?;
    Ok(saved)
}

/// 404 unless the path exists (path_not_found) and holds every level (level_not_found).
pub(crate) async fn levels_on_path(
    connection: &mut PgConnection,
    path: Uuid,
    levels: &[Uuid],
) -> Result<(), CareerError> {
    let found = sqlx::query("select 1 from career_path where id = $1")
        .bind(path)
        .fetch_optional(&mut *connection)
        .await?;
    if found.is_none() {
        return Err(PATH_NOT_FOUND);
    }
    // Distinct ids, as Nest's `new Set(levelIds).size`.
    let (on_path, wanted): (i64, i64) = sqlx::query_as(
        "select (select count(*) from career_level where id = any($1) and path_id = $2), \
         (select count(distinct id) from unnest($1::uuid[]) as id)",
    )
    .bind(levels)
    .bind(path)
    .fetch_one(&mut *connection)
    .await?;
    if on_path == wanted {
        Ok(())
    } else {
        Err(LEVEL_NOT_FOUND)
    }
}

/// Writes the person's placement, replacing their row (the plan builder reuses it inside its
/// transaction). The caller holds the person ([`begin_for_person`]) and has checked that the
/// levels are on the path ([`levels_on_path`]).
pub(crate) async fn upsert_placement(
    connection: &mut PgConnection,
    person: Uuid,
    body: &PlacementBody,
) -> Result<PlacementResponse, CareerError> {
    let row = sqlx::query(concat!(
        "insert into career_placement (id, person_id, path_id, current_level_id, \
         target_level_id, target_date) values ($1, $2, $3, $4, $5, $6::date) \
         on conflict (person_id) do update set path_id = excluded.path_id, \
         current_level_id = excluded.current_level_id, target_level_id = excluded.target_level_id, \
         target_date = excluded.target_date, updated_at = now() returning ",
        placement_columns!()
    ))
    .bind(Uuid::new_v4())
    .bind(person)
    .bind(body.path_id)
    .bind(body.current_level_id)
    .bind(body.target_level_id)
    .bind(body.target_date.as_deref())
    .fetch_one(connection)
    .await
    // A level went between the check and the write.
    .map_err(|error| in_use(error, LEVEL_NOT_FOUND))?;
    Ok(placement(&row)?)
}

pub async fn remove_placement(
    core: &CoreContract,
    db: &PgPool,
    person: Uuid,
) -> Result<(), CareerError> {
    needs_managed(core, person).await?;
    let removed = sqlx::query("delete from career_placement where person_id = $1")
        .bind(person)
        .execute(db)
        .await?;
    if removed.rows_affected() == 0 {
        return Err(PLACEMENT_NOT_FOUND);
    }
    Ok(())
}

pub async fn list_assessments(
    core: &CoreContract,
    db: &PgPool,
    person: Uuid,
) -> Result<Vec<AssessmentResponse>, CareerError> {
    needs_managed(core, person).await?;
    let query = concat!(
        "select ",
        assessment_columns!(),
        " from assessment where person_id = $1 order by competency_id"
    );
    let rows = sqlx::query(query).bind(person).fetch_all(db).await?;
    Ok(rows.iter().map(assessment).collect::<Result<_, _>>()?)
}

pub async fn set_assessment(
    core: &CoreContract,
    db: &PgPool,
    person: Uuid,
    competency: Uuid,
    body: &AssessmentBody,
) -> Result<AssessmentResponse, CareerError> {
    let mut tx = begin_for_person(core, db, person).await?;
    competency_exists(&mut tx, competency).await?;
    let row = sqlx::query(concat!(
        "insert into assessment (id, person_id, competency_id, self_level, manager_level, \
         assessed_on) values ($1, $2, $3, $4, $5, $6::date) \
         on conflict (person_id, competency_id) do update set self_level = excluded.self_level, \
         manager_level = excluded.manager_level, assessed_on = excluded.assessed_on, \
         updated_at = now() returning ",
        assessment_columns!()
    ))
    .bind(Uuid::new_v4())
    .bind(person)
    .bind(competency)
    .bind(body.self_level)
    .bind(body.manager_level)
    .bind(&body.assessed_on)
    .fetch_one(&mut *tx)
    .await
    // The competency went between the check and the write.
    .map_err(|error| in_use(error, COMPETENCY_NOT_FOUND))?;
    tx.commit().await?;
    Ok(assessment(&row)?)
}

pub async fn list_skills(
    core: &CoreContract,
    db: &PgPool,
    person: Uuid,
) -> Result<Vec<SkillResponse>, CareerError> {
    needs_managed(core, person).await?;
    let query = concat!(
        "select ",
        skill_columns!(),
        " from skill_to_grow where person_id = $1 order by competency_id"
    );
    let rows = sqlx::query(query).bind(person).fetch_all(db).await?;
    Ok(rows.iter().map(skill).collect::<Result<_, _>>()?)
}

pub async fn set_skill(
    core: &CoreContract,
    db: &PgPool,
    person: Uuid,
    competency: Uuid,
    body: &SkillBody,
) -> Result<SkillResponse, CareerError> {
    let mut tx = begin_for_person(core, db, person).await?;
    competency_exists(&mut tx, competency).await?;
    let saved = upsert_skill(&mut tx, person, competency, body).await?;
    tx.commit().await?;
    Ok(saved)
}

/// 404 competency_not_found unless the competency exists (on any path).
pub(crate) async fn competency_exists(
    connection: &mut PgConnection,
    competency: Uuid,
) -> Result<(), CareerError> {
    let found = sqlx::query("select 1 from career_competency where id = $1")
        .bind(competency)
        .fetch_optional(connection)
        .await?;
    found.map(|_| ()).ok_or(COMPETENCY_NOT_FOUND)
}

/// Writes one skill to grow, replacing the person's row for that competency (the plan builder
/// reuses it inside its transaction). The caller holds the person ([`begin_for_person`]) and
/// has checked the competency.
pub(crate) async fn upsert_skill(
    connection: &mut PgConnection,
    person: Uuid,
    competency: Uuid,
    body: &SkillBody,
) -> Result<SkillResponse, CareerError> {
    let row = sqlx::query(concat!(
        "insert into skill_to_grow (id, person_id, competency_id, now_level, target_level, \
         draft) values ($1, $2, $3, $4, $5, $6) \
         on conflict (person_id, competency_id) do update set now_level = excluded.now_level, \
         target_level = excluded.target_level, draft = excluded.draft, updated_at = now() \
         returning ",
        skill_columns!()
    ))
    .bind(Uuid::new_v4())
    .bind(person)
    .bind(competency)
    .bind(body.now_level)
    .bind(body.target_level)
    .bind(body.draft)
    .fetch_one(connection)
    .await
    // The competency went between the check and the write.
    .map_err(|error| in_use(error, COMPETENCY_NOT_FOUND))?;
    Ok(skill(&row)?)
}

/// Assessments and skills to grow: one row per person and competency.
#[derive(Clone, Copy)]
pub enum PerCompetency {
    Assessment,
    Skill,
}

pub async fn remove(
    core: &CoreContract,
    db: &PgPool,
    table: PerCompetency,
    person: Uuid,
    competency: Uuid,
) -> Result<(), CareerError> {
    needs_managed(core, person).await?;
    let (query, missing) = match table {
        PerCompetency::Assessment => (
            "delete from assessment where person_id = $1 and competency_id = $2",
            ASSESSMENT_NOT_FOUND,
        ),
        PerCompetency::Skill => (
            "delete from skill_to_grow where person_id = $1 and competency_id = $2",
            SKILL_NOT_FOUND,
        ),
    };
    let removed = sqlx::query(query)
        .bind(person)
        .bind(competency)
        .execute(db)
        .await?;
    if removed.rows_affected() == 0 {
        return Err(missing);
    }
    Ok(())
}
