//! What the features and modules may rely on: the signed-in manager and the proofs that the
//! rights were checked (lot R4 step 3; replaces the rights part of `apps/api/src/rights/`).
//!
//! A service that touches a person takes a [`Managed<PersonId>`]; one that touches a team takes
//! a [`ManagerOf<TeamId>`]. Only [`RightsService`] builds them, so a route that skipped the
//! check does not compile. The chain starts at a session token: [`ManagerContext`] comes only
//! from [`RightsService::manager_for_session`], which finds the session row, so no caller can
//! name the manager. Local mode's one manager comes from [`RightsService::local_manager`], on a
//! service built with [`RightsService::local`] only.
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

mod gdpr;
mod key_rotation;
mod keys;
mod proofs;
mod rights;
mod sign_in;

pub use bosco_db::accounts::OidcIdentity;
pub use bosco_crypto::{CryptoError, MasterKey, Plaintext, load_master_key_from_file};
pub use gdpr::{
    ErasureStep, ExportedAccount, ExportedAttachment, ExportedAuditEntry, ExportedMembership,
    ExportedPerson, ExportedTeam, GdprCall, GdprError, GdprService, GdprSubject, JsTime,
    MODULE_ERASE_TIMEOUT, PersonExport, RetentionFailed, RetentionService, RetentionSettings,
};
pub use key_rotation::{
    DEFAULT_ROTATION_BATCH_SIZE, MasterKeyRotationError, MasterKeyRotationResult,
    rotate_master_key, rotate_master_key_at,
};
pub use keys::{
    KEY_EXISTS, KeyError, MASTER_KEY_RETRY_AFTER_SECONDS, ManagerKeyStatus, ManagerKeys,
    MasterKeyStartupError, NO_MANAGER_KEY, NO_MASTER_KEY, load_master_key,
};
pub use proofs::{ArchivedOneOnOneRead, Managed, ManagerContext, ManagerOf, PersonId, TeamId};
pub use rights::{
    ArchivedOneOnOne, RightsError, RightsService, SESSION_LIFETIME_SECONDS, local_manager_identity,
};

// People and teams (lot R4 step 4).
pub mod module_jobs;
pub mod people;
pub mod people_csv;
pub mod teams;
pub mod validation;

// What `bosco-api` needs of the core database. It reaches the database only through this crate:
// `deny.toml` bans a direct `bosco-api` -> `bosco-db` dependency.
pub use bosco_db::modules::is_module_name;
pub use bosco_db::{DbError, DriverError, accounts, connect, migrate, sessions};
pub use sign_in::{SignInError, sign_in};
pub use sqlx::PgPool;
