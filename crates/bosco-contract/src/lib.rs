//! What the features and modules may rely on: the signed-in manager and the proofs that the
//! rights were checked (lot R4 step 3; replaces the rights part of `apps/api/src/rights/`).
//!
//! A service that touches a person takes a [`Managed<PersonId>`]; one that touches a team takes
//! a [`ManagerOf<TeamId>`]. Only [`RightsService`] builds them, so a route that skipped the
//! check does not compile. The chain starts at a session token: [`ManagerContext`] comes only
//! from [`RightsService::manager_for_session`], which finds the session row, so no caller can
//! name the manager. Local mode's one manager comes from [`RightsService::local_manager`], on a
//! service built with [`RightsService::local`] only, which takes a `bosco-db` grant: only
//! `bosco-core` builds it (`bosco_core::local_rights`); so does [`ManagerKeys::new`].
//!
//! A proof is a snapshot of one check, not a lock: a handover can land between the check and a
//! write. Writes still go through the `bosco-db` functions that filter on the manager under the
//! people-writes lock, called with the proof's `manager()` and `subject()`.
//!
//! Code outside the crate can only use what it was handed:
//!
//! ```
//! use bosco_contract::{
//!     ArchivedOneOnOneRead, Managed, ManagerContext, ManagerOf, PersonId, RightsError,
//!     RightsService, TeamId,
//! };
//!
//! async fn check(
//!     rights: &RightsService,
//!     session_token: &str,
//! ) -> Result<(Managed<PersonId>, ManagerOf<TeamId>), RightsError> {
//!     let manager: ManagerContext = rights.manager_for_session(session_token).await?;
//!     let person = rights.managed(&manager, PersonId(uuid::Uuid::nil())).await?;
//!     let team = rights.manager_of(&manager, TeamId(uuid::Uuid::nil())).await?;
//!     Ok((person, team))
//! }
//!
//! fn read(proof: &ArchivedOneOnOneRead) -> PersonId {
//!     proof.author()
//! }
//! ```
//!
//! None of these forge a proof: each must fail to compile. Every name they use compiles in the
//! example above, so the forging line is the only error. (Stable rustdoc does not check the
//! error codes; they say which error is meant.)
//!
//! ```compile_fail,E0451
//! use bosco_contract::{Managed, PersonId};
//! let id = PersonId(uuid::Uuid::nil());
//! let forged = Managed { manager: id, subject: id };
//! ```
//!
//! ```compile_fail,E0451
//! use bosco_contract::{ManagerOf, PersonId, TeamId};
//! let forged = ManagerOf { manager: PersonId(uuid::Uuid::nil()), subject: TeamId(uuid::Uuid::nil()) };
//! ```
//!
//! ```compile_fail,E0451
//! use bosco_contract::{ManagerContext, PersonId};
//! let forged = ManagerContext { person_id: PersonId(uuid::Uuid::nil()) };
//! ```
//!
//! ```compile_fail,E0451
//! use bosco_contract::{ArchivedOneOnOneRead, PersonId};
//! let id = PersonId(uuid::Uuid::nil());
//! let forged = ArchivedOneOnOneRead { reader: id, author: id, person: id };
//! ```
//!
//! ```compile_fail,E0624
//! use bosco_contract::{Managed, PersonId};
//! let id = PersonId(uuid::Uuid::nil());
//! let forged = Managed::new(id, id);
//! ```
//!
//! ```compile_fail,E0624
//! use bosco_contract::{ManagerContext, PersonId};
//! let forged = ManagerContext::new(PersonId(uuid::Uuid::nil()));
//! ```
//!
//! ```compile_fail,E0624
//! use bosco_contract::{ManagerOf, PersonId, TeamId};
//! let forged = ManagerOf::new(PersonId(uuid::Uuid::nil()), TeamId(uuid::Uuid::nil()));
//! ```
//!
//! ```compile_fail,E0624
//! use bosco_contract::{ArchivedOneOnOneRead, PersonId};
//! let id = PersonId(uuid::Uuid::nil());
//! let forged = ArchivedOneOnOneRead::new(id, id, id);
//! ```
//!
//! ```compile_fail,E0599
//! // Not Clone: a proof answers for its own check, it is not kept for later.
//! fn keep(proof: bosco_contract::Managed<bosco_contract::PersonId>) {
//!     let copy = proof.clone();
//! }
//! ```

mod fetch;
mod gdpr;
mod keys;
mod mail;
mod module;
mod proofs;
mod rights;

// Module crates build their routes with the axum this contract was built with.
pub use axum;
// The HTTP edge module routes share with the core (bodies, path ids, Nest's error bodies).
pub use module::http;
pub use module::{
    ContractError, ContractPerson, ContractTeam, CoreContract, CoreEvent, IngestBearer,
    MAIL_LIMIT_PER_HOUR, MAX_JOB_DATA_BYTES, MAX_MAIL_BODY_BYTES, MAX_MAIL_SUBJECT_LENGTH,
    MAX_PURPOSE_LENGTH, ManagedContractPerson, ManagerHold, Module, ModuleDatabase, ModuleError,
    ModuleEvent, ModuleFuture, ModuleManifest, ModuleRight, ModuleServices, OneOnOneNote,
    PublicToken, PublicTokenError, PublicTokenHash, ResealError, ResealOneOnOne, Resealed,
    SealedField, SealedOneOnOne, one_on_one_purpose,
};

pub use bosco_crypto::{CryptoError, Plaintext};
pub use bosco_db::accounts::OidcIdentity;
pub use bosco_db::modules::ModuleMigrations;
pub use fetch::{
    FEED_FETCH_TIMEOUT, FeedFetcher, FeedValidators, FetchError, FetchOutcome, MAX_FEED_BYTES,
    MAX_FEED_REDIRECTS,
};
pub use gdpr::{
    ErasureModules, ErasureStep, ExportedAccount, ExportedAttachment, ExportedAuditEntry,
    ExportedMembership, ExportedPerson, ExportedTeam, GdprCall, GdprError, GdprService,
    GdprSubject, JsTime, MODULE_ERASE_TIMEOUT, MODULE_STATEMENT_TIMEOUT, PersonExport,
};
pub use keys::{
    KEY_EXISTS, KeyError, MASTER_KEY_RETRY_AFTER_SECONDS, ManagerKeyStatus, ManagerKeys,
    NO_MANAGER_KEY, NO_MASTER_KEY,
};
pub use mail::{MailConfigError, Mailer};
pub use proofs::{ArchivedOneOnOneRead, Managed, ManagerContext, ManagerOf, PersonId, TeamId};
pub use rights::{
    ArchivedOneOnOne, RightsError, RightsService, SESSION_LIFETIME_SECONDS, local_manager_identity,
};

// The job runner and what it runs (lot R6).
pub mod jobs;
pub mod module_jobs;
// People and teams (lot R4 step 4).
pub mod people;
pub mod people_csv;
pub mod teams;
pub mod validation;

pub use sqlx::PgPool;
