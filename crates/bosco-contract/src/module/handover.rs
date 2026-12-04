//! The 1:1 note handover of an erased manager (Nest's `GdprNoteHandover`, `SealedOneOnOne` and
//! `ResealOneOnOne`): the module lists and stores, the core opens and seals. The module never
//! sees a key or a plaintext.

use crate::PersonId;
use crate::module::ModuleFuture;

/// One sealed field of a 1:1 note: what `one_on_one_encrypt` made, and the purpose the module
/// gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedField {
    pub ciphertext: Vec<u8>,
    pub purpose: String,
}

/// One 1:1 note the erased manager wrote, as the module stored it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedOneOnOne {
    /// The person the note is about.
    pub person: PersonId,
    /// Every sealed field; may be empty.
    pub fields: Vec<SealedField>,
}

/// The note sealed again: the module stores `ciphertexts` (in the order of the fields) with
/// `owner` as the note's author. `None` is a field that no longer opens (tampered, or sealed
/// under another purpose): the core audited it, and the module deletes it, clearing a nullable
/// column or deleting the row that holds it.
#[derive(Debug, PartialEq, Eq)]
pub struct Resealed {
    pub owner: PersonId,
    pub ciphertexts: Vec<Option<Vec<u8>>>,
}

/// Why the core could not seal a note again. Opaque to the module: it propagates it (into
/// [`ModuleError::Reseal`](crate::ModuleError::Reseal)), and the core picks the answer.
#[derive(Debug, thiserror::Error)]
#[error("the core could not seal a 1:1 note again")]
pub struct ResealError(pub(crate) ResealFailure);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResealFailure {
    /// The new owner's key went since the check (Nest's `notes_owner_no_key`).
    OwnerKeyGone,
    /// A key, crypto, audit or database failure, or a note about a person not checked.
    Failed,
}

/// Opens each field with the erased manager's key and seals it for the person's current
/// manager, same person and purpose (the module's own 1:1 purpose). Audited per field.
pub trait ResealOneOnOne: Send + Sync {
    fn reseal(&self, note: SealedOneOnOne) -> ModuleFuture<'_, Result<Resealed, ResealError>>;
}
