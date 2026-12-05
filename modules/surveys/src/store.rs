//! The survey tables, in the module's schema (the module role's search path resolves them).
//! Every manager query names the author: a manager never reads or changes another's survey.

use serde_json::Value;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgExecutor, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::model::{Language, Question, SurveyBody};

/// The state a survey is in now: an open survey whose closing day has passed is closed.
macro_rules! state {
    () => {
        "case when s.state = 'open' and s.closes_on < (now() at time zone 'UTC')::date \
         then 'closed' \
         else s.state end"
    };
}

/// Answers are taken while this holds.
macro_rules! taking_answers {
    () => {
        "s.state = 'open' \
         and (s.closes_on is null or s.closes_on >= (now() at time zone 'UTC')::date)"
    };
}

pub(crate) use taking_answers;

/// A survey with its counts; never who answered.
#[derive(Debug, Clone)]
pub struct SurveyRow {
    pub id: Uuid,
    pub title: String,
    pub language: Language,
    pub questions: Vec<Question>,
    pub closes_on: Option<String>,
    pub state: String,
    pub opened_at: Option<OffsetDateTime>,
    pub closed_at: Option<OffsetDateTime>,
    pub reminded_at: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
    pub recipients: i64,
    pub sent: i64,
    pub answered: i64,
}

macro_rules! columns {
    () => {
        concat!(
            "s.id, s.title, s.language, s.questions::text as questions, s.closes_on::text as closes_on, ",
            state!(),
            " as state, s.opened_at, s.closed_at, s.reminded_at, s.created_at, \
             (select count(*) from recipient r where r.survey_id = s.id) as recipients, \
             (select count(*) from recipient r where r.survey_id = s.id \
               and r.sent_at is not null) as sent, \
             (select count(*) from recipient r where r.survey_id = s.id \
               and r.answered_at is not null) as answered"
        )
    };
}

/// Stored JSON, read as text: the module needs no sqlx JSON feature.
pub fn decode<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, sqlx::Error> {
    serde_json::from_str(text).map_err(|error| sqlx::Error::Decode(Box::new(error)))
}

fn questions_text(questions: &[Question]) -> Result<String, sqlx::Error> {
    serde_json::to_string(questions).map_err(|error| sqlx::Error::Encode(Box::new(error)))
}

fn survey(row: &PgRow) -> Result<SurveyRow, sqlx::Error> {
    let language: String = row.try_get("language")?;
    Ok(SurveyRow {
        id: row.try_get("id")?,
        title: row.try_get("title")?,
        language: Language::parse(&language)
            .ok_or_else(|| sqlx::Error::Decode("survey language out of its constraint".into()))?,
        questions: decode(row.try_get::<&str, _>("questions")?)?,
        closes_on: row.try_get("closes_on")?,
        state: row.try_get("state")?,
        opened_at: row.try_get("opened_at")?,
        closed_at: row.try_get("closed_at")?,
        reminded_at: row.try_get("reminded_at")?,
        created_at: row.try_get("created_at")?,
        recipients: row.try_get("recipients")?,
        sent: row.try_get("sent")?,
        answered: row.try_get("answered")?,
    })
}

/// The author's surveys, newest first.
pub async fn list(db: impl PgExecutor<'_>, author: Uuid) -> Result<Vec<SurveyRow>, sqlx::Error> {
    let rows = sqlx::query(concat!(
        "select ",
        columns!(),
        " from survey s where s.author_manager_id = $1 order by s.created_at desc, s.id"
    ))
    .bind(author)
    .fetch_all(db)
    .await?;
    rows.iter().map(survey).collect()
}

/// The author's survey; `None` for any other.
pub async fn find(
    db: impl PgExecutor<'_>,
    author: Uuid,
    id: Uuid,
) -> Result<Option<SurveyRow>, sqlx::Error> {
    let row = sqlx::query(concat!(
        "select ",
        columns!(),
        " from survey s where s.id = $1 and s.author_manager_id = $2"
    ))
    .bind(id)
    .bind(author)
    .fetch_optional(db)
    .await?;
    row.as_ref().map(survey).transpose()
}

/// Locks the author's survey for a change; its state now, or `None` for any other survey.
pub async fn lock(
    db: &mut PgConnection,
    author: Uuid,
    id: Uuid,
) -> Result<Option<LockedSurvey>, sqlx::Error> {
    let row = sqlx::query(concat!(
        "select ",
        state!(),
        " as state, s.closes_on < (now() at time zone 'UTC')::date as past_close, \
         extract(epoch from (s.reminded_at + interval '24 hours' - now()))::bigint \
           as remind_wait \
         from survey s where s.id = $1 and s.author_manager_id = $2 for update"
    ))
    .bind(id)
    .bind(author)
    .fetch_optional(db)
    .await?;
    row.map(|row| {
        Ok(LockedSurvey {
            state: row.try_get("state")?,
            past_close: row
                .try_get::<Option<bool>, _>("past_close")?
                .unwrap_or(false),
            remind_wait: row
                .try_get::<Option<i64>, _>("remind_wait")?
                .filter(|seconds| *seconds > 0),
        })
    })
    .transpose()
}

pub struct LockedSurvey {
    pub state: String,
    /// The closing day has passed.
    pub past_close: bool,
    /// Seconds before another reminder may go; `None` when one may go now.
    pub remind_wait: Option<i64>,
}

/// The person ids a survey asks, in no particular order.
pub async fn recipients(db: impl PgExecutor<'_>, survey: Uuid) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar("select person_id from recipient where survey_id = $1 order by person_id")
        .bind(survey)
        .fetch_all(db)
        .await
}

pub async fn insert(
    db: &mut PgConnection,
    author: Uuid,
    body: &SurveyBody,
) -> Result<Uuid, sqlx::Error> {
    let id = Uuid::new_v4();
    sqlx::query(
        "insert into survey (id, author_manager_id, title, language, questions, closes_on) \
         values ($1, $2, $3, $4, $5::jsonb, $6::date)",
    )
    .bind(id)
    .bind(author)
    .bind(&body.title)
    .bind(body.language.as_str())
    .bind(questions_text(&body.questions)?)
    .bind(&body.closes_on)
    .execute(&mut *db)
    .await?;
    set_recipients(db, id, &body.recipients()).await?;
    Ok(id)
}

/// Replaces a draft's fields and recipients; the caller holds its lock.
pub async fn replace(
    db: &mut PgConnection,
    id: Uuid,
    body: &SurveyBody,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "update survey set title = $2, language = $3, questions = $4::jsonb, \
         closes_on = $5::date where id = $1",
    )
    .bind(id)
    .bind(&body.title)
    .bind(body.language.as_str())
    .bind(questions_text(&body.questions)?)
    .bind(&body.closes_on)
    .execute(&mut *db)
    .await?;
    sqlx::query("delete from recipient where survey_id = $1")
        .bind(id)
        .execute(&mut *db)
        .await?;
    set_recipients(db, id, &body.recipients()).await
}

async fn set_recipients(
    db: &mut PgConnection,
    survey: Uuid,
    people: &[Uuid],
) -> Result<(), sqlx::Error> {
    let ids: Vec<Uuid> = people.iter().map(|_| Uuid::new_v4()).collect();
    sqlx::query(
        "insert into recipient (id, survey_id, person_id) \
         select id, $1, person_id from unnest($2::uuid[], $3::uuid[]) as t(id, person_id)",
    )
    .bind(survey)
    .bind(&ids)
    .bind(people)
    .execute(db)
    .await?;
    Ok(())
}

/// Opens a locked draft.
pub async fn open(db: &mut PgConnection, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("update survey set state = 'open', opened_at = now() where id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// Closes a locked open survey; the unused tokens go with it.
pub async fn close(db: &mut PgConnection, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("update survey set state = 'closed', closed_at = now() where id = $1")
        .bind(id)
        .execute(&mut *db)
        .await?;
    sqlx::query("update recipient set token_hash = null where survey_id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// Records a reminder on a locked open survey.
pub async fn mark_reminded(db: &mut PgConnection, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("update survey set reminded_at = now() where id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

/// The recipients of a survey, (recipient, person); only those without an answer if
/// `unanswered`.
pub async fn recipient_rows(
    db: &mut PgConnection,
    id: Uuid,
    unanswered: bool,
) -> Result<Vec<(Uuid, Uuid)>, sqlx::Error> {
    sqlx::query_as(
        "select id, person_id from recipient where survey_id = $1 \
         and (not $2 or answered_at is null) order by id",
    )
    .bind(id)
    .bind(unanswered)
    .fetch_all(db)
    .await
}

pub async fn delete(db: impl PgExecutor<'_>, author: Uuid, id: Uuid) -> Result<bool, sqlx::Error> {
    let deleted = sqlx::query("delete from survey where id = $1 and author_manager_id = $2")
        .bind(id)
        .bind(author)
        .execute(db)
        .await?;
    Ok(deleted.rows_affected() == 1)
}

/// The stored answers of a survey, in random order: the order says nothing about who.
pub async fn answers(db: impl PgExecutor<'_>, survey: Uuid) -> Result<Vec<Value>, sqlx::Error> {
    let texts: Vec<String> = sqlx::query_scalar(
        "select answers::text from answer where survey_id = $1 order by random()",
    )
    .bind(survey)
    .fetch_all(db)
    .await?;
    texts.iter().map(|text| decode(text)).collect()
}

/// Stores one anonymous answer: the survey and the values, nothing else.
pub async fn insert_answer(
    db: &mut PgConnection,
    survey: Uuid,
    answers: &Value,
) -> Result<(), sqlx::Error> {
    sqlx::query("insert into answer (id, survey_id, answers) values ($1, $2, $3::jsonb)")
        .bind(Uuid::new_v4())
        .bind(survey)
        .bind(answers.to_string())
        .execute(db)
        .await?;
    Ok(())
}

/// Closed surveys closed before `older_than`, by hand or by their closing day.
pub async fn purge_closed(
    db: impl PgExecutor<'_>,
    older_than: OffsetDateTime,
) -> Result<u64, sqlx::Error> {
    let deleted = sqlx::query(
        "delete from survey where (state = 'closed' and closed_at < $1) \
         or (state = 'open' and closes_on < ($1 at time zone 'UTC')::date)",
    )
    .bind(older_than)
    .execute(db)
    .await?;
    Ok(deleted.rows_affected())
}
