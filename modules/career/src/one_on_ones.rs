//! 1:1s (`one-on-ones.service.ts`, the 1:1 tables of `schema.ts`) of the people a manager
//! manages. The author writes them while they manage the person; once archived (manager change)
//! they are read-only, read by their author and, under the core's sharing rule, by the person's
//! current manager. Every field is sealed for the author through the contract's 1:1 API, bound
//! to the person; the ids come from the stored row, never from a request.

use bosco_contract::{CoreContract, PersonId};
use sqlx::{PgConnection, PgExecutor, PgPool, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::errors::{
    AGENDA_CHANGED, CareerError, ITEM_NOT_FOUND, ONE_ON_ONE_NOT_FOUND, PERSON_NOT_MANAGED,
    READ_ONLY, TOO_MANY_ITEMS,
};
use crate::hold::begin_for_person;
pub use crate::one_on_one_rows::{
    OneOnOneRow, about, actions_of, agenda_of, find, find_locked, find_shared,
};
use crate::one_on_ones_routes::{
    ActionItemResponse, AgendaItemResponse, OneOnOneResponse, OneOnOneSummaryResponse,
};

/// Items per list of one 1:1: bounds the decryptions a read makes (`ITEMS_MAX`).
pub const ITEMS_MAX: i64 = 100;

/// Encryption purposes (Nest's `PURPOSES`, byte for byte): the field and its row (and the 1:1
/// of an item), so a ciphertext copied to another field, row or 1:1 no longer decrypts. The
/// core adds the module and the person.
pub struct PURPOSES;

impl PURPOSES {
    pub fn private_notes(id: Uuid) -> String {
        format!("one_on_one.private_notes:{id}")
    }

    pub fn shared_summary(id: Uuid) -> String {
        format!("one_on_one.shared_summary:{id}")
    }

    pub fn agenda_item(id: Uuid, item: Uuid) -> String {
        format!("one_on_one_agenda_item.text:{id}:{item}")
    }

    pub fn action_item(id: Uuid, item: Uuid) -> String {
        format!("one_on_one_action_item.text:{id}:{item}")
    }
}

/// Active (writable) only while its author manages the person and wrote it during this
/// attachment: derived from the core, not from `archived_at` alone, since the handover event
/// may not have run yet and a return A to B to A must not revive a first-tenure 1:1.
pub fn is_active(row: &OneOnOneRow, me: PersonId, managed_since: Option<OffsetDateTime>) -> bool {
    row.manager_id == me.0
        && managed_since.is_some_and(|since| row.created_at >= since)
        && row.archived_at.is_none()
}

pub async fn managed_since(
    core: &CoreContract,
    person: Uuid,
) -> Result<Option<OffsetDateTime>, CareerError> {
    Ok(core
        .find_person(PersonId(person))
        .await?
        .map(|managed| managed.managed_since))
}

/// One field, opened with its author's key under the core's 1:1 rule; the core binds the
/// person, so a ciphertext moved to another row, field or person does not open.
async fn opened(
    core: &CoreContract,
    row: &OneOnOneRow,
    ciphertext: Option<&[u8]>,
    purpose: String,
) -> Result<String, CareerError> {
    let Some(ciphertext) = ciphertext else {
        return Ok(String::new());
    };
    // Refused although allowed a moment ago: the rule changed in between, same answer.
    let plaintext = core
        .one_on_one_decrypt(&row.note(ciphertext, purpose))
        .await?
        .ok_or(ONE_ON_ONE_NOT_FOUND)?;
    // TextDecoder's replacement of invalid UTF-8, as Nest reads it.
    Ok(String::from_utf8_lossy(plaintext.expose_secret()).into_owned())
}

pub fn summary(
    row: &OneOnOneRow,
    writable: bool,
    action_item_count: i64,
) -> OneOnOneSummaryResponse {
    OneOnOneSummaryResponse::new(row, writable, action_item_count)
}

/// The 1:1 with every field decrypted; the caller has checked that `core` may read it.
pub async fn read_one_on_one(
    db: &PgPool,
    core: &CoreContract,
    row: &OneOnOneRow,
    writable: bool,
) -> Result<OneOnOneResponse, CareerError> {
    let id = row.id;
    let mut agenda = Vec::new();
    for item in agenda_of(db, id).await? {
        let text = opened(
            core,
            row,
            Some(&item.text),
            PURPOSES::agenda_item(id, item.id),
        )
        .await?;
        agenda.push(AgendaItemResponse::new(
            item.id,
            text,
            item.source.unwrap_or_default(),
        ));
    }
    let mut action_items = Vec::new();
    for item in actions_of(db, id).await? {
        let text = opened(
            core,
            row,
            Some(&item.text),
            PURPOSES::action_item(id, item.id),
        )
        .await?;
        action_items.push(ActionItemResponse::new(item.id, text, item.done_at));
    }
    let private_notes = opened(
        core,
        row,
        row.private_notes.as_deref(),
        PURPOSES::private_notes(id),
    )
    .await?;
    let shared_summary = opened(
        core,
        row,
        row.shared_summary.as_deref(),
        PURPOSES::shared_summary(id),
    )
    .await?;
    Ok(OneOnOneResponse::new(
        row,
        writable,
        private_notes,
        shared_summary,
        agenda,
        action_items,
    ))
}

/// The person's 1:1s the caller can read, latest first; 404 when there are none to show.
pub async fn list(
    core: &CoreContract,
    db: &PgPool,
    person: Uuid,
) -> Result<Vec<OneOnOneSummaryResponse>, CareerError> {
    let me = core.manager_id();
    let since = managed_since(core, person).await?;
    let rows = sqlx::query(concat!(
        "select ",
        row_columns!(),
        ", (select count(*) from one_on_one_action_item a \
         where a.one_on_one_id = o.id) as action_item_count from one_on_one o \
         where person_id = $1 order by scheduled_at desc, id desc"
    ))
    .bind(person)
    .fetch_all(db)
    .await?;
    // The core's rule, once per author: their 1:1s show only if their fields would open.
    let mut readable: Vec<(Uuid, bool)> = Vec::new();
    let mut visible = Vec::new();
    for row in &rows {
        let one = OneOnOneRow::from_row(row)?;
        let count: i64 = row.try_get("action_item_count")?;
        let known = readable
            .iter()
            .find(|(author, _)| *author == one.manager_id);
        let allowed = match known {
            Some((_, allowed)) => *allowed,
            None => {
                let allowed = core
                    .one_on_one_can_read(PersonId(person), PersonId(one.manager_id))
                    .await?;
                readable.push((one.manager_id, allowed));
                allowed
            }
        };
        if allowed {
            visible.push(summary(&one, is_active(&one, me, since), count));
        }
    }
    if since.is_none() && visible.is_empty() {
        return Err(PERSON_NOT_MANAGED);
    }
    Ok(visible)
}

pub async fn create(
    core: &CoreContract,
    db: &PgPool,
    person: Uuid,
    scheduled_at: OffsetDateTime,
) -> Result<OneOnOneResponse, CareerError> {
    let mut tx = begin_for_person(core, db, person).await?;
    let row = sqlx::query(concat!(
        "insert into one_on_one (id, person_id, manager_id, scheduled_at) \
         values ($1, $2, $3, $4) returning ",
        row_columns!(),
        ""
    ))
    .bind(Uuid::new_v4())
    .bind(person)
    .bind(core.manager_id().0)
    .bind(scheduled_at)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    let row = OneOnOneRow::from_row(&row)?;
    Ok(OneOnOneResponse::new(
        &row,
        true,
        String::new(),
        String::new(),
        Vec::new(),
        Vec::new(),
    ))
}

/// The 1:1 if the core lets the caller read its author's notes (else 404), and whether they may
/// change it.
pub async fn access(
    core: &CoreContract,
    db: &PgPool,
    id: Uuid,
) -> Result<(OneOnOneRow, bool), CareerError> {
    let row = find(db, id).await?.ok_or(ONE_ON_ONE_NOT_FOUND)?;
    let (person, author) = (PersonId(row.person_id), PersonId(row.manager_id));
    if !core.one_on_one_can_read(person, author).await? {
        return Err(ONE_ON_ONE_NOT_FOUND);
    }
    let me = core.manager_id();
    if row.manager_id != me.0 {
        return Ok((row, false));
    }
    let since = managed_since(core, row.person_id).await?;
    let writable = is_active(&row, me, since);
    Ok((row, writable))
}

/// 404 when the caller cannot read the 1:1, 409 when they can but not change it.
async fn writable(core: &CoreContract, db: &PgPool, id: Uuid) -> Result<OneOnOneRow, CareerError> {
    match access(core, db, id).await? {
        (row, true) => Ok(row),
        (_, false) => Err(READ_ONLY),
    }
}

/// Sealed for the author through the core's 1:1 API, bound to the 1:1's person.
pub(crate) async fn seal(
    core: &CoreContract,
    person: Uuid,
    text: &str,
    purpose: &str,
) -> Result<Vec<u8>, CareerError> {
    // Handed over since the check: no longer the person's manager.
    core.one_on_one_encrypt(PersonId(person), text.as_bytes(), purpose)
        .await?
        .ok_or(READ_ONLY)
}

/// Locks the 1:1 row for the transaction, so a handover's archive waits for this write, then
/// checks the core's attachment again: a handover may have committed since the first check.
/// shortcut: a handover committing between this check and the commit still slips through (the
/// core's attachment cannot be locked from a module); the archive stamp then closes the row.
pub(crate) async fn lock_active(
    core: &CoreContract,
    tx: &mut PgConnection,
    id: Uuid,
) -> Result<(), CareerError> {
    let me = core.manager_id();
    let locked = sqlx::query(concat!(
        "select ",
        row_columns!(),
        " from one_on_one where id = $1 and manager_id = $2 \
         and archived_at is null for update"
    ))
    .bind(id)
    .bind(me.0)
    .fetch_optional(&mut *tx)
    .await?;
    let locked = locked
        .as_ref()
        .map(OneOnOneRow::from_row)
        .transpose()?
        .ok_or(READ_ONLY)?;
    let since = managed_since(core, locked.person_id).await?;
    if is_active(&locked, me, since) {
        Ok(())
    } else {
        Err(READ_ONLY)
    }
}

/// Only the fields given change.
pub struct OneOnOneChanges {
    pub scheduled_at: Option<OffsetDateTime>,
    pub private_notes: Option<String>,
    pub shared_summary: Option<String>,
}

pub async fn update(
    core: &CoreContract,
    db: &PgPool,
    id: Uuid,
    changes: OneOnOneChanges,
) -> Result<(), CareerError> {
    let row = writable(core, db, id).await?;
    let mut private_notes = None;
    if let Some(text) = &changes.private_notes {
        private_notes = Some(seal(core, row.person_id, text, &PURPOSES::private_notes(id)).await?);
    }
    let mut shared_summary = None;
    if let Some(text) = &changes.shared_summary {
        shared_summary =
            Some(seal(core, row.person_id, text, &PURPOSES::shared_summary(id)).await?);
    }
    let mut tx = db.begin().await?;
    lock_active(core, &mut tx, id).await?;
    sqlx::query(
        "update one_on_one set updated_at = now(), scheduled_at = coalesce($3, scheduled_at), \
         private_notes = coalesce($4, private_notes), \
         shared_summary = coalesce($5, shared_summary) \
         where id = $1 and manager_id = $2 and archived_at is null",
    )
    .bind(id)
    .bind(core.manager_id().0)
    .bind(changes.scheduled_at)
    .bind(private_notes)
    .bind(shared_summary)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn add_agenda_item(
    core: &CoreContract,
    db: &PgPool,
    id: Uuid,
    text: String,
) -> Result<AgendaItemResponse, CareerError> {
    let row = writable(core, db, id).await?;
    let item = Uuid::new_v4();
    let sealed = seal(core, row.person_id, &text, &PURPOSES::agenda_item(id, item)).await?;
    let mut tx = db.begin().await?;
    lock_active(core, &mut tx, id).await?;
    append_agenda_item(&mut tx, id, item, &sealed, "manual").await?;
    tx.commit().await?;
    Ok(AgendaItemResponse::new(item, text, "manual".to_owned()))
}

/// Appends a sealed item to a locked 1:1's agenda, within the item cap.
pub(crate) async fn append_agenda_item(
    tx: &mut PgConnection,
    id: Uuid,
    item: Uuid,
    sealed: &[u8],
    source: &str,
) -> Result<(), CareerError> {
    let used = sqlx::query(
        "select count(*) as items, max(position) as last from one_on_one_agenda_item \
         where one_on_one_id = $1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    let items: i64 = used.try_get("items")?;
    if items >= ITEMS_MAX {
        return Err(TOO_MANY_ITEMS);
    }
    let last: Option<i32> = used.try_get("last")?;
    sqlx::query(
        "insert into one_on_one_agenda_item (id, one_on_one_id, position, text, source) \
         values ($1, $2, $3, $4, $5)",
    )
    .bind(item)
    .bind(id)
    .bind(last.map_or(0, |last| last.saturating_add(1)))
    .bind(sealed)
    .bind(source)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

pub async fn reorder_agenda(
    core: &CoreContract,
    db: &PgPool,
    id: Uuid,
    item_ids: &[Uuid],
) -> Result<(), CareerError> {
    writable(core, db, id).await?;
    let mut tx = db.begin().await?;
    lock_active(core, &mut tx, id).await?;
    let known: Vec<Uuid> =
        sqlx::query_scalar("select id from one_on_one_agenda_item where one_on_one_id = $1")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
    let complete =
        item_ids.len() == known.len() && item_ids.iter().all(|item| known.contains(item));
    if !complete {
        return Err(AGENDA_CHANGED);
    }
    for (position, item) in item_ids.iter().enumerate() {
        sqlx::query(
            "update one_on_one_agenda_item set position = $3, updated_at = now() \
             where id = $1 and one_on_one_id = $2",
        )
        .bind(item)
        .bind(id)
        .bind(i32::try_from(position).unwrap_or(i32::MAX))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn remove_agenda_item(
    core: &CoreContract,
    db: &PgPool,
    id: Uuid,
    item: Uuid,
) -> Result<(), CareerError> {
    writable(core, db, id).await?;
    let mut tx = db.begin().await?;
    lock_active(core, &mut tx, id).await?;
    let removed =
        sqlx::query("delete from one_on_one_agenda_item where id = $1 and one_on_one_id = $2")
            .bind(item)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    if removed.rows_affected() == 0 {
        return Err(ITEM_NOT_FOUND);
    }
    tx.commit().await?;
    Ok(())
}

pub async fn add_action_item(
    core: &CoreContract,
    db: &PgPool,
    id: Uuid,
    text: String,
) -> Result<ActionItemResponse, CareerError> {
    let row = writable(core, db, id).await?;
    let item = Uuid::new_v4();
    let sealed = seal(core, row.person_id, &text, &PURPOSES::action_item(id, item)).await?;
    let mut tx = db.begin().await?;
    lock_active(core, &mut tx, id).await?;
    let used: i64 =
        sqlx::query_scalar("select count(*) from one_on_one_action_item where one_on_one_id = $1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    if used >= ITEMS_MAX {
        return Err(TOO_MANY_ITEMS);
    }
    sqlx::query("insert into one_on_one_action_item (id, one_on_one_id, text) values ($1, $2, $3)")
        .bind(item)
        .bind(id)
        .bind(&sealed)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(ActionItemResponse::new(item, text, None))
}

pub async fn set_action_item_done(
    core: &CoreContract,
    db: &PgPool,
    id: Uuid,
    item: Uuid,
    done: bool,
) -> Result<(), CareerError> {
    writable(core, db, id).await?;
    let mut tx = db.begin().await?;
    lock_active(core, &mut tx, id).await?;
    let changed = sqlx::query(
        "update one_on_one_action_item set done_at = case when $3 then now() end, \
         updated_at = now() where id = $1 and one_on_one_id = $2",
    )
    .bind(item)
    .bind(id)
    .bind(done)
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 0 {
        return Err(ITEM_NOT_FOUND);
    }
    tx.commit().await?;
    Ok(())
}

/// Archives the person's active 1:1s written by the manager who handed them over
/// (`archiveHandedOver`, Nest's `person.handed-over` handler until R6).
pub async fn archive_handed_over(
    db: impl PgExecutor<'_>,
    person: Uuid,
    previous_manager: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "update one_on_one set archived_at = now(), updated_at = now() \
         where person_id = $1 and manager_id = $2 and archived_at is null",
    )
    .bind(person)
    .bind(previous_manager)
    .execute(db)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;

    #[test]
    fn purposes_are_nest_purposes() {
        let id = Uuid::parse_str("0b8c1d1e-2f3a-4b5c-8d6e-7f8091a2b3c4").unwrap();
        let item = Uuid::parse_str("1c9d2e2f-3a4b-4c5d-9e6f-8091a2b3c4d5").unwrap();
        let pair = "0b8c1d1e-2f3a-4b5c-8d6e-7f8091a2b3c4:1c9d2e2f-3a4b-4c5d-9e6f-8091a2b3c4d5";
        assert_eq!(
            PURPOSES::private_notes(id),
            "one_on_one.private_notes:0b8c1d1e-2f3a-4b5c-8d6e-7f8091a2b3c4"
        );
        assert_eq!(
            PURPOSES::shared_summary(id),
            "one_on_one.shared_summary:0b8c1d1e-2f3a-4b5c-8d6e-7f8091a2b3c4"
        );
        assert_eq!(
            PURPOSES::agenda_item(id, item),
            format!("one_on_one_agenda_item.text:{pair}")
        );
        assert_eq!(
            PURPOSES::action_item(id, item),
            format!("one_on_one_action_item.text:{pair}")
        );
    }

    #[test]
    fn active_follows_the_core_attachment() {
        let me = Uuid::new_v4();
        let now = OffsetDateTime::now_utc();
        let row = |manager_id: Uuid, archived_at: Option<OffsetDateTime>| OneOnOneRow {
            id: Uuid::new_v4(),
            person_id: Uuid::new_v4(),
            manager_id,
            scheduled_at: now,
            private_notes: None,
            shared_summary: None,
            archived_at,
            created_at: now,
        };
        let earlier = Some(now - Duration::hours(1));
        assert!(
            is_active(&row(me, None), PersonId(me), earlier),
            "mine, this tenure"
        );
        assert!(
            !is_active(&row(me, None), PersonId(me), None),
            "not managed"
        );
        let later = Some(now + Duration::hours(1));
        assert!(
            !is_active(&row(me, None), PersonId(me), later),
            "first tenure"
        );
        assert!(
            !is_active(&row(me, Some(now)), PersonId(me), earlier),
            "archived"
        );
        assert!(
            !is_active(&row(Uuid::new_v4(), None), PersonId(me), earlier),
            "not mine"
        );
    }
}
