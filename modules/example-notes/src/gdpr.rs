//! The GDPR hooks (`notes.gdpr.ts`): the export of the notes the exporting manager can open,
//! the handover of an erased manager's notes, and the erasure of every note naming the person.

use bosco_contract::{
    ContractError, CoreContract, JsTime, ModuleDatabase, ModuleError, PersonId, ResealOneOnOne,
    SealedField, SealedOneOnOne,
};
use serde::Serialize;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::notes;

/// A note in a GDPR export: only the ones the exporting manager may read in clear.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ExportedNote {
    id: Uuid,
    created_at: JsTime,
    text: String,
}

/// The notes about the person the exporting manager can open: their own, and with
/// ONE_ON_ONE_SHARING on, the archived notes of the person's previous managers. The core
/// decides; what it refuses, or cannot open, is left out entirely.
pub async fn export(
    person: PersonId,
    core: &CoreContract,
    db: &ModuleDatabase,
) -> Result<Value, ModuleError> {
    let rows = notes::about(db.pool(), person.0, None).await?;
    let mut exported = Vec::new();
    for row in rows {
        let plaintext = match core.one_on_one_decrypt(&row.stored()).await {
            Ok(Some(plaintext)) => plaintext,
            Ok(None)
            | Err(
                ContractError::NotDecryptable
                | ContractError::NoManagerKey
                | ContractError::EncryptionNotConfigured,
            ) => continue,
            Err(other) => return Err(other.into()),
        };
        exported.push(ExportedNote {
            id: row.id,
            created_at: JsTime(row.created_at),
            // TextDecoder's replacement of invalid UTF-8, as Nest reads it.
            text: String::from_utf8_lossy(plaintext.expose_secret()).into_owned(),
        });
    }
    Ok(serde_json::json!({ "notes": exported }))
}

/// Deletes the notes about the person, and any note they wrote as a manager still left (one
/// written during the erasure): once their key is gone, nobody can open it. Idempotent.
pub async fn erase(person: PersonId, connection: &mut PgConnection) -> Result<(), ModuleError> {
    notes::delete_of(connection, person.0).await?;
    Ok(())
}

/// The distinct people the notes `author` wrote are about.
pub async fn handover_subjects(
    author: PersonId,
    connection: &mut PgConnection,
) -> Result<Vec<PersonId>, ModuleError> {
    let subjects = notes::subjects_of(connection, author.0).await?;
    Ok(subjects.into_iter().map(PersonId).collect())
}

/// An erased manager's notes move to each person's current manager, sealed again by the core,
/// still archived; each note is one row, so each update stands alone. A note that no longer
/// opens goes with its row (the note is its one field).
pub async fn handover_reencrypt(
    author: PersonId,
    connection: &mut PgConnection,
    reseal: &dyn ResealOneOnOne,
) -> Result<(), ModuleError> {
    for row in notes::written_by(&mut *connection, author.0).await? {
        let field = SealedField {
            ciphertext: row.ciphertext.clone(),
            purpose: notes::purpose_of(row.id),
        };
        let note = SealedOneOnOne {
            person: PersonId(row.person_id),
            fields: vec![field],
        };
        let resealed = reseal.reseal(note).await?;
        match resealed.ciphertexts.into_iter().next() {
            Some(Some(ciphertext)) => {
                let owner = resealed.owner.0;
                notes::hand_over(&mut *connection, row.id, author.0, owner, &ciphertext).await?;
            }
            Some(None) => notes::delete_written(&mut *connection, row.id, author.0).await?,
            None => {
                return Err(ModuleError::Other(
                    "The core returned no ciphertext.".into(),
                ));
            }
        }
    }
    Ok(())
}
