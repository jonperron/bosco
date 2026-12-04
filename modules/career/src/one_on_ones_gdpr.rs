//! The 1:1 GDPR hooks (`one-on-ones.gdpr.ts`): the export of the 1:1s the exporting manager can
//! open, the handover of an erased manager's 1:1s, and the erasure of every 1:1 naming the
//! person.

use bosco_contract::{
    ContractError, CoreContract, ModuleDatabase, ModuleError, PersonId, ResealOneOnOne,
    SealedField, SealedOneOnOne,
};
use sqlx::{Acquire, PgConnection};
use uuid::Uuid;

use crate::errors::CareerError;
use crate::one_on_ones::{self, PURPOSES};
use crate::one_on_ones_routes::OneOnOneResponse;

/// The person's 1:1s the exporting manager can read, decrypted, oldest first. What they cannot
/// open (refused, no key, no encryption, does not open) is left out without a trace.
pub async fn export(
    person: PersonId,
    core: &CoreContract,
    db: &ModuleDatabase,
) -> Result<Vec<OneOnOneResponse>, ModuleError> {
    let mut exported = Vec::new();
    for row in one_on_ones::about(db.pool(), person.0).await? {
        if !core
            .one_on_one_can_read(person, PersonId(row.manager_id))
            .await?
        {
            continue;
        }
        // readOnly carries no meaning in an export: every 1:1 is shown as read-only.
        match one_on_ones::read_one_on_one(db.pool(), core, &row, false).await {
            Ok(read) => exported.push(read),
            // Nest's `unreadable` skips a refusal (not found) only; any other coded error fails.
            Err(
                CareerError::Coded(_, "one_on_one_not_found", _)
                | CareerError::Contract(
                    ContractError::NotDecryptable
                    | ContractError::NoManagerKey
                    | ContractError::EncryptionNotConfigured,
                ),
            ) => {}
            Err(CareerError::Contract(other)) => return Err(other.into()),
            Err(CareerError::Module(error)) => return Err(error),
            Err(
                CareerError::Coded(..)
                | CareerError::Http(_)
                | CareerError::BadRequest(_)
                | CareerError::PathBusy
                | CareerError::PeopleBusy,
            ) => {
                return Err(ModuleError::Other("Unexpected 1:1 export failure.".into()));
            }
        }
    }
    Ok(exported)
}

/// The distinct people the 1:1s `author` wrote are about.
pub async fn handover_subjects(
    author: PersonId,
    connection: &mut PgConnection,
) -> Result<Vec<PersonId>, ModuleError> {
    let subjects: Vec<Uuid> =
        sqlx::query_scalar("select distinct person_id from one_on_one where manager_id = $1")
            .bind(author.0)
            .fetch_all(connection)
            .await?;
    Ok(subjects.into_iter().map(PersonId).collect())
}

/// An erased manager's 1:1s move to each person's current manager: every field and item sealed
/// again by the core, under the same purpose, in one transaction per 1:1, still archived.
pub async fn handover_reencrypt(
    author: PersonId,
    connection: &mut PgConnection,
    reseal: &dyn ResealOneOnOne,
) -> Result<(), ModuleError> {
    let ids: Vec<Uuid> = sqlx::query_scalar("select id from one_on_one where manager_id = $1")
        .bind(author.0)
        .fetch_all(&mut *connection)
        .await?;
    for id in ids {
        let mut tx = connection.begin().await?;
        hand_over_one(&mut tx, id, author, reseal).await?;
        tx.commit().await?;
    }
    Ok(())
}

/// Where a field's new ciphertext goes back.
enum Slot {
    Agenda(Uuid),
    Action(Uuid),
    PrivateNotes,
    SharedSummary,
}

async fn hand_over_one(
    tx: &mut PgConnection,
    id: Uuid,
    author: PersonId,
    reseal: &dyn ResealOneOnOne,
) -> Result<(), ModuleError> {
    // Locked, and still the erased manager's: a retry or a concurrent run moves it only once.
    let Some(row) = one_on_ones::find_locked(&mut *tx, id, author.0).await? else {
        return Ok(());
    };
    let mut slots = Vec::new();
    let mut fields = Vec::new();
    for item in one_on_ones::agenda_of(&mut *tx, id).await? {
        slots.push(Slot::Agenda(item.id));
        fields.push(sealed(item.text, PURPOSES::agenda_item(id, item.id)));
    }
    for item in one_on_ones::actions_of(&mut *tx, id).await? {
        slots.push(Slot::Action(item.id));
        fields.push(sealed(item.text, PURPOSES::action_item(id, item.id)));
    }
    if let Some(notes) = &row.private_notes {
        slots.push(Slot::PrivateNotes);
        fields.push(sealed(notes.clone(), PURPOSES::private_notes(id)));
    }
    if let Some(summary) = &row.shared_summary {
        slots.push(Slot::SharedSummary);
        fields.push(sealed(summary.clone(), PURPOSES::shared_summary(id)));
    }
    let note = SealedOneOnOne {
        person: PersonId(row.person_id),
        fields,
    };
    let resealed = reseal.reseal(note).await?;
    if resealed.ciphertexts.len() != slots.len() {
        return Err(ModuleError::Other(
            "The core returned a ciphertext count that does not match the fields.".into(),
        ));
    }
    for (slot, ciphertext) in slots.iter().zip(resealed.ciphertexts) {
        store(&mut *tx, id, slot, ciphertext).await?;
    }
    sqlx::query(
        "update one_on_one set manager_id = $2, archived_at = coalesce(archived_at, now()) \
         where id = $1",
    )
    .bind(id)
    .bind(resealed.owner.0)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

fn sealed(ciphertext: Vec<u8>, purpose: String) -> SealedField {
    SealedField {
        ciphertext,
        purpose,
    }
}

/// Writes a field's new ciphertext; `None` (a field that no longer opens) deletes it.
async fn store(
    tx: &mut PgConnection,
    id: Uuid,
    slot: &Slot,
    ciphertext: Option<Vec<u8>>,
) -> Result<(), sqlx::Error> {
    let query = match (slot, ciphertext) {
        (Slot::Agenda(item), Some(text)) => {
            sqlx::query("update one_on_one_agenda_item set text = $2 where id = $1")
                .bind(item)
                .bind(text)
        }
        (Slot::Agenda(item), None) => {
            sqlx::query("delete from one_on_one_agenda_item where id = $1").bind(item)
        }
        (Slot::Action(item), Some(text)) => {
            sqlx::query("update one_on_one_action_item set text = $2 where id = $1")
                .bind(item)
                .bind(text)
        }
        (Slot::Action(item), None) => {
            sqlx::query("delete from one_on_one_action_item where id = $1").bind(item)
        }
        (Slot::PrivateNotes, text) => {
            sqlx::query("update one_on_one set private_notes = $2 where id = $1")
                .bind(id)
                .bind(text)
        }
        (Slot::SharedSummary, text) => {
            sqlx::query("update one_on_one set shared_summary = $2 where id = $1")
                .bind(id)
                .bind(text)
        }
    };
    query.execute(tx).await?;
    Ok(())
}

/// Erasure: the 1:1s about the person, and any 1:1 they wrote as a manager still left (one
/// written during the erasure; their key goes with them); agenda and action items follow by
/// cascade. Idempotent.
pub async fn erase(person: PersonId, connection: &mut PgConnection) -> Result<(), sqlx::Error> {
    sqlx::query("delete from one_on_one where person_id = $1 or manager_id = $1")
        .bind(person.0)
        .execute(connection)
        .await?;
    Ok(())
}
