//! The GDPR slices of the career paths (`career-paths.gdpr.ts`) and the training plan
//! (`training-plan.gdpr.ts`). Paths name roles, not people: a manager's traces there are the rows
//! they changed last, and erasure removes only their name. The growth records (placement,
//! assessments, skills to grow, training items) are about the person and go with them. Team
//! budgets are team data: neither exported nor erased.

use bosco_contract::{JsTime, ModuleError, PersonId};
use serde_json::{Map, Value, json};
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Row};
use time::OffsetDateTime;
use uuid::Uuid;

fn edited_at(row: &PgRow) -> Result<Value, sqlx::Error> {
    let at: OffsetDateTime = row.try_get("edited_at")?;
    Ok(json!(JsTime(at)))
}

async fn rows(
    db: &PgPool,
    query: &'static str,
    person: Uuid,
    to_json: impl Fn(&PgRow) -> Result<Value, sqlx::Error>,
) -> Result<Value, ModuleError> {
    let rows = sqlx::query(query).bind(person).fetch_all(db).await?;
    let values: Result<Vec<Value>, sqlx::Error> = rows.iter().map(to_json).collect();
    Ok(Value::Array(values?))
}

/// The rows the person changed last, under Nest's keys: paths, levels, competencies, cells.
pub async fn export_career_paths(
    person: PersonId,
    db: &PgPool,
) -> Result<Map<String, Value>, ModuleError> {
    let id = person.0;
    let paths = rows(
        db,
        "select id, name, edited_at from career_path where edited_by = $1 order by id",
        id,
        |row| {
            Ok(json!({
                "id": row.try_get::<Uuid, _>("id")?,
                "name": row.try_get::<String, _>("name")?,
                "editedAt": edited_at(row)?,
            }))
        },
    )
    .await?;
    let levels = rows(
        db,
        "select id, path_id, name, edited_at from career_level where edited_by = $1 order by id",
        id,
        |row| {
            Ok(json!({
                "id": row.try_get::<Uuid, _>("id")?,
                "pathId": row.try_get::<Uuid, _>("path_id")?,
                "name": row.try_get::<String, _>("name")?,
                "editedAt": edited_at(row)?,
            }))
        },
    )
    .await?;
    let competencies = rows(
        db,
        "select id, path_id, name, hint, edited_at from career_competency where edited_by = $1 \
         order by id",
        id,
        |row| {
            Ok(json!({
                "id": row.try_get::<Uuid, _>("id")?,
                "pathId": row.try_get::<Uuid, _>("path_id")?,
                "name": row.try_get::<String, _>("name")?,
                "hint": row.try_get::<String, _>("hint")?,
                "editedAt": edited_at(row)?,
            }))
        },
    )
    .await?;
    let cells = rows(
        db,
        "select id, level_id, competency_id, expected_level, description, edited_at \
         from career_expectation where edited_by = $1 order by id",
        id,
        |row| {
            Ok(json!({
                "id": row.try_get::<Uuid, _>("id")?,
                "levelId": row.try_get::<Uuid, _>("level_id")?,
                "competencyId": row.try_get::<Uuid, _>("competency_id")?,
                "expectedLevel": row.try_get::<i16, _>("expected_level")?,
                "description": row.try_get::<String, _>("description")?,
                "editedAt": edited_at(row)?,
            }))
        },
    )
    .await?;
    Ok(Map::from_iter([
        ("paths".to_owned(), paths),
        ("levels".to_owned(), levels),
        ("competencies".to_owned(), competencies),
        ("cells".to_owned(), cells),
    ]))
}

/// The person's growth records, under Nest's keys: placement (or null), assessments, skills to
/// grow, training items. Days travel as `YYYY-MM-DD` text, as Drizzle's string mode.
pub async fn export_training_plan(
    person: PersonId,
    db: &PgPool,
) -> Result<Map<String, Value>, ModuleError> {
    let id = person.0;
    let placement = sqlx::query(
        "select path_id, current_level_id, target_level_id, target_date::text as target_date \
         from career_placement where person_id = $1",
    )
    .bind(id)
    .fetch_optional(db)
    .await?;
    let placement = match placement {
        None => Value::Null,
        Some(row) => json!({
            "pathId": row.try_get::<Uuid, _>("path_id")?,
            "currentLevelId": row.try_get::<Uuid, _>("current_level_id")?,
            "targetLevelId": row.try_get::<Option<Uuid>, _>("target_level_id")?,
            "targetDate": row.try_get::<Option<String>, _>("target_date")?,
        }),
    };
    let assessments = rows(
        db,
        "select competency_id, self_level, manager_level, assessed_on::text as assessed_on \
         from assessment where person_id = $1 order by competency_id",
        id,
        |row| {
            Ok(json!({
                "competencyId": row.try_get::<Uuid, _>("competency_id")?,
                "selfLevel": row.try_get::<i16, _>("self_level")?,
                "managerLevel": row.try_get::<i16, _>("manager_level")?,
                "assessedOn": row.try_get::<String, _>("assessed_on")?,
            }))
        },
    )
    .await?;
    let skills = rows(
        db,
        "select competency_id, now_level, target_level, draft from skill_to_grow \
         where person_id = $1 order by competency_id",
        id,
        |row| {
            Ok(json!({
                "competencyId": row.try_get::<Uuid, _>("competency_id")?,
                "nowLevel": row.try_get::<i16, _>("now_level")?,
                "targetLevel": row.try_get::<i16, _>("target_level")?,
                "draft": row.try_get::<bool, _>("draft")?,
            }))
        },
    )
    .await?;
    let training = rows(
        db,
        "select id, year, title, type, competency_id, when_text, cost_cents, status, draft \
         from training_item where person_id = $1 order by year, id",
        id,
        |row| {
            Ok(json!({
                "id": row.try_get::<Uuid, _>("id")?,
                "year": row.try_get::<i32, _>("year")?,
                "title": row.try_get::<String, _>("title")?,
                "type": row.try_get::<String, _>("type")?,
                "competencyId": row.try_get::<Option<Uuid>, _>("competency_id")?,
                "whenText": row.try_get::<String, _>("when_text")?,
                "costCents": row.try_get::<Option<i32>, _>("cost_cents")?,
                "status": row.try_get::<String, _>("status")?,
                "draft": row.try_get::<bool, _>("draft")?,
            }))
        },
    )
    .await?;
    Ok(Map::from_iter([
        ("placement".to_owned(), placement),
        ("assessments".to_owned(), assessments),
        ("skillsToGrow".to_owned(), skills),
        ("trainingItems".to_owned(), training),
    ]))
}

/// Every growth row about the person goes. Idempotent: a retry finishes the job.
pub async fn erase_training_plan(
    person: PersonId,
    connection: &mut PgConnection,
) -> Result<(), ModuleError> {
    for query in [
        "delete from career_placement where person_id = $1",
        "delete from assessment where person_id = $1",
        "delete from skill_to_grow where person_id = $1",
        "delete from training_item where person_id = $1",
    ] {
        sqlx::query(query)
            .bind(person.0)
            .execute(&mut *connection)
            .await?;
    }
    Ok(())
}

/// The shared paths stay for every other manager; only the erased manager's name on the rows
/// they changed last goes. Idempotent.
pub async fn erase_career_traces(
    person: PersonId,
    connection: &mut PgConnection,
) -> Result<(), ModuleError> {
    for query in [
        "update career_path set edited_by = null where edited_by = $1",
        "update career_level set edited_by = null where edited_by = $1",
        "update career_competency set edited_by = null where edited_by = $1",
        "update career_expectation set edited_by = null where edited_by = $1",
    ] {
        sqlx::query(query)
            .bind(person.0)
            .execute(&mut *connection)
            .await?;
    }
    Ok(())
}
