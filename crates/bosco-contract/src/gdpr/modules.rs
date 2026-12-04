//! The module step of an erasure (Nest's `beforeCore` in `person-erase.service.ts`): refuse
//! while a module Nest still serves holds data, hand the erased manager's 1:1 notes over, then
//! run every module's erase hook. Each module runs as its own role, on a connection whose
//! statements and lock waits are bounded by [`MODULE_STATEMENT_TIMEOUT`]; the whole step stays
//! inside [`MODULE_ERASE_TIMEOUT`](super::MODULE_ERASE_TIMEOUT).

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use bosco_crypto::ErrorKind;
use bosco_db::audit_log::{AuditAction, AuditEntry, append_audit_entry};
use bosco_db::modules::{
    ModuleError as ModuleSetupError, ModuleRole, is_module_set_up, module_role,
};
use sqlx::pool::PoolConnection;
use sqlx::{Connection, PgPool, Postgres};

use super::{ErasureStep, GdprError};
use crate::keys::{KeyError, ManagerKeys};
use crate::module::{
    Module, ModuleDatabase, ModuleError, ModuleFuture, ResealError, ResealFailure, ResealOneOnOne,
    Resealed, SealedOneOnOne, one_on_one_purpose,
};
use crate::proofs::{ManagerContext, PersonId};

/// Bound on each statement and lock wait of a module's erase step (Nest's
/// `MODULE_ERASE_TIMEOUT_MS`): Postgres cancels a statement past it, which the step's overall
/// timeout alone would not do.
pub const MODULE_STATEMENT_TIMEOUT: Duration = Duration::from_secs(5);

const ONE_ON_ONE_AUTHOR: &str = "one-on-one:author:";

/// A module the erasure runs: compiled in, with its own database and role.
struct ErasureModule {
    module: &'static dyn Module,
    db: ModuleDatabase,
    role: ModuleRole,
}

/// Every module an erasure must reach: the Rust modules compiled in (enabled or not), and the
/// modules Nest still serves (mixed running), which the Rust erasure cannot run.
pub struct ErasureModules {
    modules: Vec<ErasureModule>,
    nest_served: Vec<(&'static str, ModuleRole)>,
    statement_timeout: Duration,
}

impl ErasureModules {
    /// `compiled` is every Rust module compiled in, in registry order, with its database
    /// (`bosco_core::module_database`); `nest_served` the modules Nest still serves.
    pub fn new(
        app_connection_string: &str,
        compiled: Vec<(&'static dyn Module, ModuleDatabase)>,
        nest_served: &[&'static str],
    ) -> Result<Self, ModuleSetupError> {
        let role = |name: &str| module_role(app_connection_string, name);
        let modules = compiled
            .into_iter()
            .map(|(module, db)| {
                let role = role(module.manifest().name)?;
                Ok(ErasureModule { module, db, role })
            })
            .collect::<Result<_, ModuleSetupError>>()?;
        let nest_served = nest_served
            .iter()
            .map(|name| Ok((*name, role(name)?)))
            .collect::<Result<_, ModuleSetupError>>()?;
        Ok(Self {
            modules,
            nest_served,
            statement_timeout: MODULE_STATEMENT_TIMEOUT,
        })
    }

    /// Test-only: a shorter [`MODULE_STATEMENT_TIMEOUT`].
    #[cfg(feature = "test-support")]
    #[must_use]
    pub fn with_statement_timeout(self, statement_timeout: Duration) -> Self {
        Self {
            statement_timeout,
            ..self
        }
    }

    /// The module step, for `GdprService::erase`'s closure. A module never set up on this
    /// install (never enabled) holds no rows and has no role: skipped, as Nest does.
    pub async fn erase(&self, step: ErasureStep, keys: &ManagerKeys) -> Result<(), GdprError> {
        // shortcut: while Nest serves a module, the Rust erasure cannot run its hooks; it refuses
        // before anything moves rather than leave that module's data behind. Goes with the last
        // Nest module's port (lot R5).
        for (name, role) in &self.nest_served {
            if is_module_set_up(&step.pool, role).await? {
                tracing::error!("GDPR erasure refused: module {name} is still served by Nest");
                return Err(GdprError::ErasureIncomplete);
            }
        }
        let set_up = self.set_up(&step.pool).await?;
        // The retention purge has no actor: a departed person wrote no 1:1 notes as a manager.
        if let Some(actor) = step.call.actor {
            self.hand_over_notes(&step, &set_up, keys, actor).await?;
        }
        for module in &set_up {
            let person = step.call.person;
            let mut connection = self.connect(module).await?;
            let erased = async {
                let mut tx = connection.begin().await?;
                module.module.erase(person, &mut tx).await?;
                tx.commit().await?;
                Ok::<_, ModuleError>(())
            }
            .await;
            erased.map_err(|error| failed(module, &error))?;
        }
        Ok(())
    }

    async fn set_up(&self, pool: &PgPool) -> Result<Vec<&ErasureModule>, GdprError> {
        let mut set_up = Vec::new();
        for module in &self.modules {
            if is_module_set_up(pool, &module.role).await? {
                set_up.push(module);
            }
        }
        Ok(set_up)
    }

    /// Checks that every person the author's notes are about has a current manager with a key
    /// (refused before anything moves), then has each module seal them again for that manager.
    async fn hand_over_notes(
        &self,
        step: &ErasureStep,
        set_up: &[&ErasureModule],
        keys: &ManagerKeys,
        actor: PersonId,
    ) -> Result<(), GdprError> {
        let author = step.call.person;
        let mut owners: HashMap<PersonId, PersonId> = HashMap::new();
        for module in set_up {
            let mut connection = self.connect(module).await?;
            let subjects = module
                .module
                .note_handover_subjects(author, &mut connection)
                .await
                .map_err(|error| failed(module, &error))?;
            let unseen: Vec<PersonId> = subjects
                .into_iter()
                .filter(|subject| !owners.contains_key(subject))
                .collect();
            owners.extend(step.note_owners(&unseen).await?);
        }
        if owners.is_empty() {
            return Ok(());
        }
        let distinct: HashSet<PersonId> = owners.values().copied().collect();
        for owner in &distinct {
            let status = keys
                .status(&ManagerContext::new(*owner))
                .await
                .map_err(key_error)?;
            if !status.encryption_available {
                return Err(GdprError::NoMasterKey);
            }
            // Refused rather than creating a key the manager did not ask for (Nest's open point).
            if !status.has_key {
                return Err(GdprError::OwnerNoKey);
            }
        }
        for module in set_up {
            let resealer = Resealer {
                keys,
                pool: &step.pool,
                module: module.module.manifest().name,
                actor,
                author,
                owners: &owners,
            };
            let mut connection = self.connect(module).await?;
            module
                .module
                .note_handover_reencrypt(author, &mut connection, &resealer)
                .await
                .map_err(|error| match error {
                    ModuleError::Reseal(ResealError(ResealFailure::OwnerKeyGone)) => {
                        GdprError::OwnerNoKey
                    }
                    other => failed(module, &other),
                })?;
        }
        Ok(())
    }

    /// A connection as the module's role, closed after use, with Nest's per-statement bounds.
    async fn connect(&self, module: &ErasureModule) -> Result<PoolConnection<Postgres>, GdprError> {
        let bound = format!("{}ms", self.statement_timeout.as_millis());
        let connected = async {
            let mut connection = module.db.pool().acquire().await?;
            // The bounds must not leak back into the module's pool.
            connection.close_on_drop();
            sqlx::query(
                "select set_config('statement_timeout', $1, false), \
                 set_config('lock_timeout', $1, false)",
            )
            .bind(&bound)
            .execute(&mut *connection)
            .await?;
            Ok::<_, ModuleError>(connection)
        }
        .await;
        connected.map_err(|error| failed(module, &error))
    }
}

/// A module's failure: logged with the module and the driver code only (the message may carry
/// personal data), answered as [`GdprError::ErasureIncomplete`].
fn failed(module: &ErasureModule, error: &ModuleError) -> GdprError {
    let code = match error {
        ModuleError::Database(error) => error
            .as_database_error()
            .and_then(|database| database.code())
            .map_or_else(|| "none".to_owned(), |code| code.into_owned()),
        ModuleError::Contract(_) => "contract".to_owned(),
        ModuleError::Reseal(_) => "reseal".to_owned(),
        ModuleError::Other(_) => "none".to_owned(),
    };
    let name = module.module.manifest().name;
    tracing::error!("GDPR erasure failed in module {name} (code {code})");
    GdprError::ErasureIncomplete
}

fn key_error(error: KeyError) -> GdprError {
    match error {
        KeyError::NoMasterKey => GdprError::NoMasterKey,
        KeyError::Query(error) => GdprError::Database(error),
        other => GdprError::Key(other),
    }
}

/// A fixed label for a key failure: never its text.
fn key_kind(error: &KeyError) -> &'static str {
    match error {
        KeyError::NoMasterKey => "no master key",
        KeyError::NoManagerKey => "no manager key",
        KeyError::KeyExists => "key exists",
        KeyError::MasterKeyBusy => "master key busy",
        KeyError::MasterKeyMismatch => "master key mismatch",
        KeyError::Crypto(error) => match error.kind() {
            ErrorKind::UnsupportedFormat => "unsupported format",
            ErrorKind::CiphertextNotOpened => "not opened",
            _ => "crypto",
        },
        KeyError::Query(_) => "query",
    }
}

/// Opens with the author's key and seals for the subject's manager, under the module's own 1:1
/// purpose. Audit entries go on the core pool, outside the module's connection: they stay even
/// when the write that follows fails (more trace, never less).
struct Resealer<'a> {
    keys: &'a ManagerKeys,
    pool: &'a PgPool,
    module: &'static str,
    actor: PersonId,
    author: PersonId,
    owners: &'a HashMap<PersonId, PersonId>,
}

impl Resealer<'_> {
    async fn audit(
        &self,
        action: AuditAction,
        person: PersonId,
        purpose: String,
    ) -> Result<(), ResealError> {
        let entry = AuditEntry {
            actor_person_id: Some(self.actor.0),
            action,
            subject_person_id: Some(person.0),
            module: Some(self.module.to_owned()),
            purpose: Some(purpose),
        };
        append_audit_entry(self.pool, &entry)
            .await
            .map_err(|error| {
                let code = error.code().unwrap_or_else(|| "none".to_owned());
                tracing::error!("GDPR note handover: audit entry failed (code {code})");
                ResealError(ResealFailure::Failed)
            })
    }

    async fn reseal_note(&self, note: SealedOneOnOne) -> Result<Resealed, ResealError> {
        let failed = || ResealError(ResealFailure::Failed);
        // Written since the check (an accepted limit): this attempt fails, a retry checks again.
        let owner = *self.owners.get(&note.person).ok_or_else(failed)?;
        let author = ManagerContext::new(self.author);
        let owner_context = ManagerContext::new(owner);
        let mut ciphertexts = Vec::with_capacity(note.fields.len());
        for field in note.fields {
            let sealed_as = one_on_one_purpose(self.module, note.person, &field.purpose);
            let opened = self.keys.open(&author, &field.ciphertext, &sealed_as).await;
            let plaintext = match opened {
                Ok(plaintext) => plaintext,
                // Only a field that does not open is dropped; any other failure fails.
                Err(KeyError::Crypto(error)) if error.kind() == ErrorKind::CiphertextNotOpened => {
                    let purpose = format!("{ONE_ON_ONE_AUTHOR}{}:{}", self.author.0, field.purpose);
                    self.audit(AuditAction::Discard, note.person, purpose)
                        .await?;
                    ciphertexts.push(None);
                    continue;
                }
                Err(error) => {
                    tracing::error!("GDPR note handover: open failed ({})", key_kind(&error));
                    return Err(failed());
                }
            };
            let purpose = format!(
                "{ONE_ON_ONE_AUTHOR}{}:owner:{}:{}",
                self.author.0, owner.0, field.purpose
            );
            self.audit(AuditAction::Reencrypt, note.person, purpose)
                .await?;
            let sealed = self
                .keys
                .seal(&owner_context, plaintext.expose_secret(), &sealed_as)
                .await
                .map_err(|error| match error {
                    // The owner's key went since the check: the same answer as the check's.
                    KeyError::NoManagerKey => ResealError(ResealFailure::OwnerKeyGone),
                    other => {
                        tracing::error!("GDPR note handover: seal failed ({})", key_kind(&other));
                        failed()
                    }
                })?;
            ciphertexts.push(Some(sealed));
        }
        Ok(Resealed { owner, ciphertexts })
    }
}

impl ResealOneOnOne for Resealer<'_> {
    fn reseal(&self, note: SealedOneOnOne) -> ModuleFuture<'_, Result<Resealed, ResealError>> {
        Box::pin(self.reseal_note(note))
    }
}
