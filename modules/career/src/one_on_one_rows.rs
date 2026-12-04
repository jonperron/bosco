//! The 1:1 tables of `schema.ts`, in the module's schema (the module role's search path
//! resolves them unqualified): ids made by the module before the insert, since each field's
//! encryption purpose names its row; core ids without foreign keys. Queries bind every value.

use bosco_contract::{OneOnOneNote, PersonId};
use sqlx::postgres::PgRow;
use sqlx::{PgExecutor, Row};
use time::OffsetDateTime;
use uuid::Uuid;

/// A stored 1:1.
pub struct OneOnOneRow {
    pub id: Uuid,
    pub person_id: Uuid,
    /// The author, whose key seals every field of the 1:1.
    pub manager_id: Uuid,
    pub scheduled_at: OffsetDateTime,
    pub private_notes: Option<Vec<u8>>,
    pub shared_summary: Option<Vec<u8>>,
    pub archived_at: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
}

impl OneOnOneRow {
    pub fn from_row(row: &PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            person_id: row.try_get("person_id")?,
            manager_id: row.try_get("manager_id")?,
            scheduled_at: row.try_get("scheduled_at")?,
            private_notes: row.try_get("private_notes")?,
            shared_summary: row.try_get("shared_summary")?,
            archived_at: row.try_get("archived_at")?,
            created_at: row.try_get("created_at")?,
        })
    }

    /// One field as the core opens it: the person and the author from this row.
    pub fn note(&self, ciphertext: &[u8], purpose: String) -> OneOnOneNote {
        OneOnOneNote {
            person: PersonId(self.person_id),
            author: PersonId(self.manager_id),
            ciphertext: ciphertext.to_vec(),
            purpose,
        }
    }
}

pub struct ItemRow {
    pub id: Uuid,
    pub text: Vec<u8>,
    /// Agenda items: `manual` or `plan_builder`.
    pub source: Option<String>,
    /// Action items.
    pub done_at: Option<OffsetDateTime>,
}

pub async fn find(db: impl PgExecutor<'_>, id: Uuid) -> Result<Option<OneOnOneRow>, sqlx::Error> {
    let row = sqlx::query(concat!(
        "select ",
        row_columns!(),
        " from one_on_one where id = $1"
    ))
    .bind(id)
    .fetch_optional(db)
    .await?;
    row.as_ref().map(OneOnOneRow::from_row).transpose()
}

pub async fn agenda_of(db: impl PgExecutor<'_>, id: Uuid) -> Result<Vec<ItemRow>, sqlx::Error> {
    let rows = sqlx::query(
        "select id, text, source from one_on_one_agenda_item where one_on_one_id = $1 \
         order by position, id",
    )
    .bind(id)
    .fetch_all(db)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(ItemRow {
                id: row.try_get("id")?,
                text: row.try_get("text")?,
                source: row.try_get("source")?,
                done_at: None,
            })
        })
        .collect()
}

pub async fn actions_of(db: impl PgExecutor<'_>, id: Uuid) -> Result<Vec<ItemRow>, sqlx::Error> {
    let rows = sqlx::query(
        "select id, text, done_at from one_on_one_action_item where one_on_one_id = $1 \
         order by created_at, id",
    )
    .bind(id)
    .fetch_all(db)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(ItemRow {
                id: row.try_get("id")?,
                text: row.try_get("text")?,
                source: None,
                done_at: row.try_get("done_at")?,
            })
        })
        .collect()
}

/// The 1:1s about `person`, oldest first.
pub async fn about(db: impl PgExecutor<'_>, person: Uuid) -> Result<Vec<OneOnOneRow>, sqlx::Error> {
    let rows = sqlx::query(concat!(
        "select ",
        row_columns!(),
        " from one_on_one where person_id = $1 order by scheduled_at, id"
    ))
    .bind(person)
    .fetch_all(db)
    .await?;
    rows.iter().map(OneOnOneRow::from_row).collect()
}

/// The 1:1, locked for the transaction, while `author` still wrote it.
pub async fn find_locked(
    db: impl PgExecutor<'_>,
    id: Uuid,
    author: Uuid,
) -> Result<Option<OneOnOneRow>, sqlx::Error> {
    let row = sqlx::query(concat!(
        "select ",
        row_columns!(),
        " from one_on_one where id = $1 and manager_id = $2 for update"
    ))
    .bind(id)
    .bind(author)
    .fetch_optional(db)
    .await?;
    row.as_ref().map(OneOnOneRow::from_row).transpose()
}

/// The 1:1, share-locked for the transaction: a handover's archive waits for the caller.
pub async fn find_shared(
    db: impl PgExecutor<'_>,
    id: Uuid,
) -> Result<Option<OneOnOneRow>, sqlx::Error> {
    let row = sqlx::query(concat!(
        "select ",
        row_columns!(),
        " from one_on_one where id = $1 for share"
    ))
    .bind(id)
    .fetch_optional(db)
    .await?;
    row.as_ref().map(OneOnOneRow::from_row).transpose()
}
