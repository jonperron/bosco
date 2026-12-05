//! The note table (`note.table.ts`), in the module's schema: the module role's search path
//! resolves the unqualified `note`. The ids are core ids, without foreign keys: the module
//! cannot see the core schema. Queries bind every value; the ciphertext is what
//! `one_on_one_encrypt` sealed for the author, the plaintext is never stored.

use bosco_contract::{OneOnOneNote, PersonId};
use sqlx::postgres::PgRow;
use sqlx::{PgExecutor, Row};
use time::OffsetDateTime;
use uuid::Uuid;

/// The encryption purpose binds the ciphertext to its row; the core adds the module and the
/// person (Nest's `purposeOf`, byte for byte).
pub fn purpose_of(note: Uuid) -> String {
    format!("note:{note}")
}

/// A stored note.
pub struct NoteRow {
    pub id: Uuid,
    pub person_id: Uuid,
    pub author_manager_id: Uuid,
    pub ciphertext: Vec<u8>,
    pub created_at: OffsetDateTime,
    /// Set when the author handed the person over: the note is then read-only.
    pub archived_at: Option<OffsetDateTime>,
}

impl NoteRow {
    fn from_row(row: &PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            person_id: row.try_get("person_id")?,
            author_manager_id: row.try_get("author_manager_id")?,
            ciphertext: row.try_get("ciphertext")?,
            created_at: row.try_get("created_at")?,
            archived_at: row.try_get("archived_at")?,
        })
    }

    /// What the core needs to open it, from the row only.
    pub fn stored(&self) -> OneOnOneNote {
        OneOnOneNote {
            person: PersonId(self.person_id),
            author: PersonId(self.author_manager_id),
            ciphertext: self.ciphertext.clone(),
            purpose: purpose_of(self.id),
        }
    }
}

/// The notes about `person`, oldest first; only those `author` wrote when given.
pub async fn about(
    db: impl PgExecutor<'_>,
    person: Uuid,
    author: Option<Uuid>,
) -> Result<Vec<NoteRow>, sqlx::Error> {
    let rows = sqlx::query(
        "select id, person_id, author_manager_id, ciphertext, created_at, archived_at from note \
         where person_id = $1 and ($2::uuid is null or author_manager_id = $2) \
         order by created_at, id",
    )
    .bind(person)
    .bind(author)
    .fetch_all(db)
    .await?;
    rows.iter().map(NoteRow::from_row).collect()
}

/// Stores a new note; answers the stored row.
pub async fn insert(
    db: impl PgExecutor<'_>,
    id: Uuid,
    person: Uuid,
    author: Uuid,
    ciphertext: &[u8],
) -> Result<NoteRow, sqlx::Error> {
    let row = sqlx::query(
        "insert into note (id, person_id, author_manager_id, ciphertext) values ($1, $2, $3, $4) \
         returning id, person_id, author_manager_id, ciphertext, created_at, archived_at",
    )
    .bind(id)
    .bind(person)
    .bind(author)
    .bind(ciphertext)
    .fetch_one(db)
    .await?;
    NoteRow::from_row(&row)
}

/// The distinct people the notes `author` wrote are about.
pub async fn subjects_of(db: impl PgExecutor<'_>, author: Uuid) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar("select distinct person_id from note where author_manager_id = $1")
        .bind(author)
        .fetch_all(db)
        .await
}

/// Every note `author` wrote.
pub async fn written_by(
    db: impl PgExecutor<'_>,
    author: Uuid,
) -> Result<Vec<NoteRow>, sqlx::Error> {
    let rows = sqlx::query(
        "select id, person_id, author_manager_id, ciphertext, created_at, archived_at from note \
         where author_manager_id = $1",
    )
    .bind(author)
    .fetch_all(db)
    .await?;
    rows.iter().map(NoteRow::from_row).collect()
}

/// Moves the note to `owner`, sealed for them, archived; only while `author` still wrote it.
pub async fn hand_over(
    db: impl PgExecutor<'_>,
    note: Uuid,
    author: Uuid,
    owner: Uuid,
    ciphertext: &[u8],
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "update note set author_manager_id = $3, ciphertext = $4, \
         archived_at = coalesce(archived_at, now()) where id = $1 and author_manager_id = $2",
    )
    .bind(note)
    .bind(author)
    .bind(owner)
    .bind(ciphertext)
    .execute(db)
    .await?;
    Ok(())
}

/// Deletes the note, only while `author` still wrote it.
pub async fn delete_written(
    db: impl PgExecutor<'_>,
    note: Uuid,
    author: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query("delete from note where id = $1 and author_manager_id = $2")
        .bind(note)
        .bind(author)
        .execute(db)
        .await?;
    Ok(())
}

/// Archives the person's active notes `previous_manager` wrote (Nest's `ArchiveOnHandover`):
/// neither moved nor active any more.
pub async fn archive_handed_over(
    db: impl PgExecutor<'_>,
    person: Uuid,
    previous_manager: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "update note set archived_at = now() \
         where person_id = $1 and author_manager_id = $2 and archived_at is null",
    )
    .bind(person)
    .bind(previous_manager)
    .execute(db)
    .await?;
    Ok(())
}

/// Deletes the notes about the person, and any note they wrote as a manager still left.
pub async fn delete_of(db: impl PgExecutor<'_>, person: Uuid) -> Result<u64, sqlx::Error> {
    let done = sqlx::query("delete from note where person_id = $1 or author_manager_id = $1")
        .bind(person)
        .execute(db)
        .await?;
    Ok(done.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn purposes_are_nest_purpose_of() {
        let id = Uuid::parse_str("0b8c1d1e-2f3a-4b5c-8d6e-7f8091a2b3c4").unwrap();
        assert_eq!(purpose_of(id), "note:0b8c1d1e-2f3a-4b5c-8d6e-7f8091a2b3c4");
    }
}
