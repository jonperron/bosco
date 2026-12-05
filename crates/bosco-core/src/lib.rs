//! Core-only operations of the Rust backend: what `bosco-api` needs and the module crates must
//! not reach. Module crates (lot R5) depend on `bosco-contract` only; `deny.toml` bans
//! `bosco-core` and `bosco-db` for them.
//!
//! - the installation master key: [`load_master_key`] (load the configured file, check it
//!   against the stored state) and [`rotate_master_key`];
//! - the manager keys service: [`manager_keys`], the only way to a
//!   [`ManagerKeys`](bosco_contract::ManagerKeys), which holds the master key;
//! - local mode's rights: [`local_rights`], the only way to a
//!   [`RightsService::local`](bosco_contract::RightsService::local) and so to its
//!   [`local_manager`](bosco_contract::RightsService::local_manager);
//! - the GDPR erasure: [`erase_person`] (local mode's manager comes from the rights service,
//!   never from the caller) and the [`RetentionService`] purge, which erases across every
//!   manager with no rights proof;
//! - the sign-in writes: [`sign_in`] turns a verified OIDC identity into an account and a
//!   session, so a way to a signed-in manager;
//! - the core database calls `bosco-api` makes (connect, migrate, accounts, sessions), so that
//!   `bosco-api` never depends on `bosco-db`.
//!
//! Through this crate these compile:
//!
//! ```
//! async fn core(pool: sqlx::PgPool, old: &bosco_core::MasterKey, new: &bosco_core::MasterKey) {
//!     let rights = bosco_core::local_rights(pool.clone(), false);
//!     let _manager = rights.local_manager().await;
//!     let _rotated = bosco_core::rotate_master_key(&pool, old, new, 100).await;
//!     let _keys = bosco_core::manager_keys(pool.clone(), None);
//!     let identity = bosco_contract::local_manager_identity();
//!     let _token = bosco_core::sign_in(&pool, &identity, None).await;
//!     let _purge = bosco_core::RetentionService::new(pool.clone());
//! }
//!
//! async fn erase(
//!     gdpr: &bosco_contract::GdprService,
//!     rights: &bosco_contract::RightsService,
//!     subject: bosco_contract::GdprSubject,
//! ) {
//!     let _erased = bosco_core::erase_person(gdpr, rights, subject, |_| async { Ok(()) }).await;
//! }
//! ```
//!
//! With `bosco-contract` alone, none does: each block below must fail to compile.
//!
//! (Stable rustdoc does not check the error codes; they say which error is meant.)
//!
//! ```compile_fail,E0061
//! // The local rights need a `bosco_db::accounts::CoreGrant`, out of a module's reach.
//! fn local(pool: bosco_contract::PgPool) -> bosco_contract::RightsService {
//!     bosco_contract::RightsService::local(pool, false)
//! }
//! ```
//!
//! ```compile_fail,E0277
//! // Nor can inference build the grant without naming `bosco_db`.
//! fn local(pool: bosco_contract::PgPool) -> bosco_contract::RightsService {
//!     bosco_contract::RightsService::local(pool, false, Default::default())
//! }
//! ```
//!
//! ```compile_fail,E0277
//! fn keys(pool: bosco_contract::PgPool) -> bosco_contract::ManagerKeys {
//!     bosco_contract::ManagerKeys::new(pool, None, Default::default())
//! }
//! ```
//!
//! ```compile_fail,E0432
//! // The master key type is not re-exported either.
//! use bosco_contract::MasterKey;
//! ```
//!
//! ```compile_fail,E0425
//! async fn rotate(pool: &bosco_contract::PgPool, key: &bosco_crypto::MasterKey) {
//!     let _ = bosco_contract::rotate_master_key(pool, key, key, 100).await;
//! }
//! ```
//!
//! ```compile_fail,E0425
//! async fn rotate_at(pool: &bosco_contract::PgPool, key: &bosco_crypto::MasterKey) {
//!     let _ = bosco_contract::rotate_master_key_at(pool, key, key, 100, 1).await;
//! }
//! ```
//!
//! ```compile_fail,E0425
//! async fn load(pool: &bosco_contract::PgPool) {
//!     let _ = bosco_contract::load_master_key(pool, None).await;
//! }
//! ```
//!
//! ```compile_fail,E0425
//! // Nor can a module turn an identity of its choosing into a session.
//! async fn sign_in(pool: &bosco_contract::PgPool, identity: &bosco_contract::OidcIdentity) {
//!     let _ = bosco_contract::sign_in(pool, identity, None).await;
//! }
//! ```
//!
//! ```compile_fail,E0433
//! // The account and session writes are not re-exported either.
//! use bosco_contract::sessions::create_session;
//! ```
//!
//! ```compile_fail,E0432
//! // Nor the retention purge, which erases across every manager with no rights proof.
//! use bosco_contract::RetentionService;
//! ```
//!
//! ```compile_fail,E0061
//! // The erasure takes a `CoreGrant` too, so a module cannot skip local mode's guard.
//! async fn erase(
//!     gdpr: &bosco_contract::GdprService,
//!     rights: &bosco_contract::RightsService,
//!     subject: bosco_contract::GdprSubject,
//! ) {
//!     let _ = gdpr.erase(subject, rights, |_| async { Ok(()) }).await;
//! }
//! ```

mod key_rotation;
mod master_key;
mod retention;
mod retention_job;
mod sign_in;

use std::future::Future;

use bosco_contract::{
    ErasureStep, GdprError, GdprService, GdprSubject, ManagerKeys, Module, ModuleDatabase,
    RightsService,
};
use bosco_db::accounts::CoreGrant;
use sqlx::PgPool;

pub use bosco_crypto::{MasterKey, load_master_key_from_file};
pub use key_rotation::{
    DEFAULT_ROTATION_BATCH_SIZE, MasterKeyRotationError, MasterKeyRotationResult,
    rotate_master_key, rotate_master_key_at,
};
pub use master_key::{MasterKeyStartupError, load_master_key};
pub use retention::{ModuleRetention, RetentionFailed, RetentionService, RetentionSettings};
pub use retention_job::{RETENTION_PURGE, RetentionPurgeError, RetentionPurgeTask};
pub use sign_in::{SignInError, sign_in};

// What `bosco-api` needs of the core database. It reaches the database only through this crate:
// `deny.toml` bans a direct `bosco-api` -> `bosco-db` dependency.
pub use bosco_db::modules::{ModuleError as ModuleSetupError, is_module_name};
pub use bosco_db::{DbError, DriverError, accounts, connect, migrate, sessions};

/// The rights of a local-mode install (`GOOGLE_AUTH_ENABLED` off). Build it only behind the
/// local-mode check: its [`RightsService::local_manager`] signs in without a session.
pub fn local_rights(pool: PgPool, one_on_one_sharing: bool) -> RightsService {
    RightsService::local(pool, one_on_one_sharing, CoreGrant::issue())
}

/// The manager keys service; `master_key` is what [`load_master_key`] returned at startup.
pub fn manager_keys(pool: PgPool, master_key: Option<MasterKey>) -> ManagerKeys {
    ManagerKeys::new(pool, master_key, CoreGrant::issue())
}

/// The module's own database: a lazy pool as its own Postgres role (the role Nest uses).
pub fn module_database(
    app_connection_string: &str,
    module: &dyn Module,
) -> Result<ModuleDatabase, ModuleSetupError> {
    ModuleDatabase::connect_lazy(
        app_connection_string,
        module.manifest().name,
        CoreGrant::issue(),
    )
}

/// The setup part of Nest's `startEnabledModules`: creates or refreshes the role and schema of
/// each enabled module, and of each disabled one set up before (the erasure runs its hook
/// against the current schema), then applies their migrations as their roles. Never drops.
pub async fn set_up_modules(
    pool: &PgPool,
    app_connection_string: &str,
    registered: &[&'static dyn Module],
    enabled: &[&'static dyn Module],
) -> Result<(), ModuleSetupError> {
    let setup = |module: &&'static dyn Module| bosco_db::modules::ModuleSetup {
        name: module.manifest().name.to_owned(),
        migrations: module.manifest().migrations,
    };
    // Nest's order: the enabled ones as BOSCO_MODULES names them, then those set up before.
    let mut setups: Vec<_> = enabled.iter().map(setup).collect();
    for module in registered {
        let name = module.manifest().name;
        if enabled.iter().any(|on| on.manifest().name == name) {
            continue;
        }
        let role = bosco_db::modules::module_role(app_connection_string, name)?;
        if bosco_db::modules::is_module_set_up(pool, &role).await? {
            setups.push(setup(module));
        }
    }
    bosco_db::modules::set_up_modules(
        pool,
        app_connection_string,
        &setups,
        bosco_db::modules::LOCK_WAIT,
    )
    .await
}

/// The GDPR erasure of the subject ([`GdprService::erase`]), the erase route's way in. With
/// [`local_rights`], local mode's manager is refused ([`GdprError::LocalSelfErasure`]).
/// `before_core` is the module step, bounded by [`bosco_contract::MODULE_ERASE_TIMEOUT`].
pub async fn erase_person<F, Fut>(
    gdpr: &GdprService,
    rights: &RightsService,
    subject: GdprSubject,
    before_core: F,
) -> Result<(), GdprError>
where
    F: FnOnce(ErasureStep) -> Fut,
    Fut: Future<Output = Result<(), GdprError>>,
{
    gdpr.erase(subject, rights, before_core, CoreGrant::issue())
        .await
}
