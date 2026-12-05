//! The GDPR hooks. Export: the surveys a person was asked, never whether they answered (with
//! live results, that would link an answer to them) nor the answers, which nothing links to
//! them. Erasure of a person: their recipient rows (their
//! anonymous answers stay, no longer linked to anyone); of a manager: their surveys, with the
//! recipients and answers.

use bosco_contract::{CoreContract, JsTime, ModuleDatabase, ModuleError, PersonId};
use serde::Serialize;
use serde_json::Value;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Asked {
    survey_id: Uuid,
    title: String,
    sent_at: Option<JsTime>,
}

/// Every survey the person was asked, whoever wrote it: the rows are about them.
pub async fn export(
    person: PersonId,
    _core: &CoreContract,
    db: &ModuleDatabase,
) -> Result<Value, ModuleError> {
    let rows = sqlx::query(
        "select s.id, s.title, r.sent_at \
         from recipient r join survey s on s.id = r.survey_id \
         where r.person_id = $1 order by s.created_at, s.id",
    )
    .bind(person.0)
    .fetch_all(db.pool())
    .await?;
    let surveys = rows
        .iter()
        .map(|row| {
            Ok(Asked {
                survey_id: row.try_get("id")?,
                title: row.try_get("title")?,
                sent_at: row.try_get::<Option<_>, _>("sent_at")?.map(JsTime),
            })
        })
        .collect::<Result<Vec<Asked>, sqlx::Error>>()?;
    Ok(serde_json::json!({ "surveys": surveys }))
}

/// Deletes the person's recipient rows and the surveys they wrote as a manager. Idempotent.
pub async fn erase(person: PersonId, connection: &mut PgConnection) -> Result<(), ModuleError> {
    // Surveys before recipients: the lock order of the routes, answers and jobs.
    sqlx::query("delete from survey where author_manager_id = $1")
        .bind(person.0)
        .execute(&mut *connection)
        .await?;
    sqlx::query("delete from recipient where person_id = $1")
        .bind(person.0)
        .execute(&mut *connection)
        .await?;
    Ok(())
}
