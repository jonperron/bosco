//! What a module is to the core (lot R5; replaces `packages/module-sdk`): a [`ModuleManifest`]
//! and a [`Module`] implementation. `bosco-api` registers modules from a fixed list (compile
//! time); `BOSCO_MODULES` picks among them at runtime. A module reaches the core only through the
//! [`CoreContract`] it is handed and its own [`ModuleDatabase`].
//!
//! Its routes are mounted under `/api/modules/<name>`, behind the core's session and manager
//! checks; a handler takes the request's [`CoreContract`] as an extractor (Nest's
//! `CORE_CONTRACT`). The manifest declares the module's events and jobs
//! ([`ModuleManifest::events`], [`ModuleManifest::jobs`]); the job runner ([`crate::jobs`])
//! hands them to [`Module::handle_event`] and [`Module::run_job`] with the contract of the
//! manager the core stored with the work.

mod contract;
mod handover;
pub mod http;
mod public_token;

use std::future::Future;
use std::pin::Pin;
use std::str::FromStr;
use std::time::Duration;

use axum::Router;
use bosco_db::accounts::CoreGrant;
use serde_json::{Map, Value};
use sqlx::postgres::PgConnectOptions;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;

use crate::PersonId;
use crate::people::PersonHandedOver;

pub use contract::{
    ContractError, ContractPerson, ContractTeam, CoreContract, MAIL_LIMIT_PER_HOUR,
    MAX_JOB_DATA_BYTES, MAX_MAIL_BODY_BYTES, MAX_MAIL_SUBJECT_LENGTH, MAX_PURPOSE_LENGTH,
    ManagedContractPerson, ManagerHold, ModuleServices, OneOnOneNote, one_on_one_purpose,
};
pub(crate) use handover::ResealFailure;
pub use handover::{ResealError, ResealOneOnOne, Resealed, SealedField, SealedOneOnOne};
pub use public_token::{IngestBearer, PublicToken, PublicTokenError, PublicTokenHash};

/// What a module may ask of the core; the contract refuses any call its manifest omits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleRight {
    /// `people:read`: the manager's people and teams.
    PeopleRead,
    /// `crypto`: encrypt and decrypt with the manager's key, 1:1 notes.
    Crypto,
    /// `events:subscribe`: handle core events.
    EventsSubscribe,
    /// `jobs`: queue and run the module's own jobs.
    Jobs,
    /// `people:email`: the email of a person the manager manages now.
    PeopleEmail,
    /// `mail`: mail a person the manager manages now, at the address core holds. Startup
    /// refuses an enabled module with this right when SMTP is not configured.
    Mail,
    /// `public`: serve [`Module::public_routes`] without a session (token-scoped forms).
    Public,
    /// `ingest`: serve [`Module::ingest_routes`] to machine clients (CI pipelines), without a
    /// session, behind a bearer token the module checks.
    Ingest,
    /// `fetch`: fetch a feed over HTTP through the core's guarded fetcher
    /// ([`CoreContract::fetch_feed`]). Needs no configuration.
    Fetch,
}

impl ModuleRight {
    /// The name Nest's manifests use.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PeopleRead => "people:read",
            Self::Crypto => "crypto",
            Self::EventsSubscribe => "events:subscribe",
            Self::Jobs => "jobs",
            Self::PeopleEmail => "people:email",
            Self::Mail => "mail",
            Self::Public => "public",
            Self::Ingest => "ingest",
            Self::Fetch => "fetch",
        }
    }
}

/// The core events a module may handle (Nest's `CoreEvents`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreEvent {
    /// `person.handed-over`.
    PersonHandedOver,
}

/// A core event as a module's handler gets it (Nest's `CoreEvents`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleEvent {
    /// `person.handed-over`; the handler gets the previous manager's contract.
    PersonHandedOver(PersonHandedOver),
}

impl ModuleEvent {
    /// Which event it is, as manifests declare it.
    pub fn kind(&self) -> CoreEvent {
        match self {
            Self::PersonHandedOver(_) => CoreEvent::PersonHandedOver,
        }
    }
}

/// How a module declares itself to the core (Nest's `ModuleManifest`, without the Nest classes).
#[derive(Debug)]
pub struct ModuleManifest {
    /// Lowercase words joined by single hyphens, at most 40 characters; the `BOSCO_MODULES` name.
    pub name: &'static str,
    pub version: &'static str,
    pub rights: &'static [ModuleRight],
    /// The module's Drizzle migrations, embedded at build time (`include_str!` of its
    /// `migrations/meta/_journal.json` and each SQL file), applied into the module's schema as
    /// its own role. Embedded, so the binary runs without the source tree (Docker image).
    pub migrations: bosco_db::modules::ModuleMigrations,
    /// The core events the module handles ([`Module::handle_event`]). Needs `events:subscribe`.
    pub events: &'static [CoreEvent],
    /// The module's job names, lowercase words joined by hyphens ([`Module::run_job`]). Needs
    /// `jobs`.
    pub jobs: &'static [&'static str],
    /// True when the module implements [`Module::purge`]: needed for a retention in
    /// `MODULE_RETENTION_DAYS`.
    pub purge: bool,
}

impl ModuleManifest {
    /// The module's Postgres schema: `module_<name>`, hyphens as underscores.
    pub fn schema(&self) -> String {
        format!("module_{}", self.name.replace('-', "_"))
    }

    /// Nest's startup checks of a manifest (`isModuleName`, `assertBackgroundManifest`): a bad
    /// manifest stops the application, with Nest's message.
    pub fn check(&self) -> Result<(), String> {
        let name = self.name;
        if !bosco_db::modules::is_module_name(name) {
            return Err(format!("\"{name}\" is not a module name."));
        }
        if !self.events.is_empty() && !self.rights.contains(&ModuleRight::EventsSubscribe) {
            return Err(format!(
                "Module \"{name}\" handles events without the \"events:subscribe\" right."
            ));
        }
        if !self.jobs.is_empty() && !self.rights.contains(&ModuleRight::Jobs) {
            return Err(format!(
                "Module \"{name}\" declares jobs without the \"jobs\" right."
            ));
        }
        let bad: Vec<&str> = self
            .jobs
            .iter()
            .copied()
            .filter(|job| !bosco_db::modules::is_module_name(job))
            .collect();
        if !bad.is_empty() {
            return Err(format!(
                "Module \"{name}\" has invalid job names: {}.",
                bad.join(", ")
            ));
        }
        Ok(())
    }
}

/// The module's own database: a pool connected as its own Postgres role, whose search path is
/// its schema. Postgres refuses that role every core table.
#[derive(Clone, Debug)]
pub struct ModuleDatabase {
    pool: PgPool,
}

impl ModuleDatabase {
    /// A lazy pool as the module's role, derived from the app's connection string (bosco-db's
    /// `module_role`, the role Nest uses). Core-only (the grant): `bosco_core::module_database`.
    pub fn connect_lazy(
        app_connection_string: &str,
        name: &str,
        _grant: CoreGrant,
    ) -> Result<Self, bosco_db::modules::ModuleError> {
        let role = bosco_db::modules::module_role(app_connection_string, name)?;
        let pool = PgPool::connect_lazy(&role.connection_string)
            .map_err(|error| bosco_db::modules::ModuleError::Query(error.into()))?;
        Ok(Self { pool })
    }

    /// [`connect_lazy`](Self::connect_lazy) with every statement bounded by `statement_timeout`
    /// on every connection (the retention purge's bound, Nest's `MODULE_PURGE_TIMEOUT_MS`).
    /// Core-only (the grant).
    pub fn connect_lazy_bounded(
        app_connection_string: &str,
        name: &str,
        statement_timeout: Duration,
        _grant: CoreGrant,
    ) -> Result<Self, bosco_db::modules::ModuleError> {
        let role = bosco_db::modules::module_role(app_connection_string, name)?;
        let options = PgConnectOptions::from_str(&role.connection_string)
            .map_err(|error| bosco_db::modules::ModuleError::Query(error.into()))?
            .options([(
                "statement_timeout",
                format!("{}ms", statement_timeout.as_millis()),
            )]);
        Ok(Self {
            pool: PgPool::connect_lazy_with(options),
        })
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }
}

/// A boxed future, so [`Module`] stays object-safe for the fixed registry.
pub type ModuleFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A module hook's failure. The core logs the kind only, never the message: keep personal data
/// out of it anyway.
#[derive(Debug, thiserror::Error)]
pub enum ModuleError {
    #[error(transparent)]
    Contract(#[from] ContractError),
    #[error("module database query failed: {0}")]
    Database(#[from] sqlx::Error),
    /// The core's re-seal refused during the 1:1 note handover: propagate it unchanged.
    #[error(transparent)]
    Reseal(#[from] ResealError),
    /// The module declares the event or job but did not implement its handler (Nest's
    /// message).
    #[error("The module has no handler for it.")]
    NoHandler,
    #[error("{0}")]
    Other(String),
}

/// A module compiled into the image. Every hook has a default: "the module declares none".
pub trait Module: Send + Sync + 'static {
    fn manifest(&self) -> &'static ModuleManifest;

    /// The module's routes, relative to `/api/modules/<name>` (so `/people/{id}/notes`). The
    /// core mounts them behind its session and manager checks.
    fn routes(&self, _db: ModuleDatabase) -> Router {
        Router::new()
    }

    /// Routes anyone may call, with no session, relative to `/api/public/modules/<name>`; the
    /// core mounts them only when the manifest has [`ModuleRight::Public`], behind a write limit
    /// per client IP. A public handler gets no [`CoreContract`] (no manager, no keys, no people):
    /// it reads and writes its own tables only, and finds its row by a [`PublicToken`] hash.
    /// The token travels in a POST body, for reading the form as for answering it, never in a
    /// path or query string, which proxies log. Unknown, malformed, expired and used tokens, and
    /// a body that carries none, answer the same [`http::HttpError::NotFound`]. Spend a
    /// single-use token in one conditional statement (`update ... set used_at = now() where
    /// token_hash = $1 and used_at is null and ...`), in the transaction that stores the answer,
    /// so two concurrent requests cannot both use it; an anonymous form stores its answer with no
    /// link back to the token's row. A POST must come from the app's own origin (its `/s` page,
    /// which reads the token from the link's fragment), as for sessions; it counts against the
    /// client IP: the TCP peer, or the right-most `X-Forwarded-For` hop when the peer is inside
    /// `TRUSTED_PROXIES` (the reverse proxy; unset, no peer is trusted).
    fn public_routes(&self, _db: ModuleDatabase) -> Router {
        Router::new()
    }

    /// Routes a machine client (a CI pipeline) calls, with no session, relative to
    /// `/api/ingest/modules/<name>`; the core mounts them only when the manifest has
    /// [`ModuleRight::Ingest`]. As for [`public_routes`](Self::public_routes): no
    /// [`CoreContract`] (the handler reads and writes its own tables only), a write limit per
    /// client IP (its own window, apart from the public routes'), a body cap,
    /// `Cache-Control: no-store`, and cookies stripped both ways. Unlike them, no origin check
    /// (a machine sends none; local mode keeps the loopback rule). Deny by default: the core
    /// answers [`http::HttpError::Unauthorized`] to a request without a well-formed
    /// `Authorization: Bearer <token>` ([`PublicTokenHash::of_bearer`]) before any module code,
    /// strips the raw header, and hands the handler the token's hash as an
    /// `axum::Extension<`[`IngestBearer`]`>`. The module looks that hash up among the
    /// [`PublicToken`]s it issued on its session routes (the plaintext shown once, never
    /// stored; each row tied to its manager, erased with them, revocable at once), kept apart
    /// from any link tokens it also issues, and answers an unknown or revoked token the same
    /// [`http::HttpError::Unauthorized`]. Only writes count against the limit: keep a GET's
    /// token lookup cheap and free of side effects. List the routes in the OpenAPI
    /// document under their mount point (`bosco-api`'s `openapi::document`), so CI authors read
    /// them there.
    fn ingest_routes(&self, _db: ModuleDatabase) -> Router {
        Router::new()
    }

    /// GDPR export (Nest's `GdprHooks.export`): what the module holds about `person` that
    /// `core`'s manager can read in clear, as JSON; `None` adds no section. Leave out entirely
    /// what `core` refuses to decrypt: no ciphertext, no count, no metadata. Runs holding the
    /// erasure locks of the people the export shows, and within `MODULE_ERASE_TIMEOUT`: read
    /// only, and never call [`CoreContract::hold_manager`] or [`CoreContract::enqueue`] here.
    fn export<'a>(
        &'a self,
        _person: PersonId,
        _core: &'a CoreContract,
        _db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<Option<Value>, ModuleError>> {
        Box::pin(async { Ok(None) })
    }

    /// GDPR erasure (Nest's `GdprErase`): deletes every row naming `person`, on `connection`, a
    /// transaction as the module's role that the core opens and bounds. Runs for every module
    /// compiled in, enabled or not; gets no contract. Must be idempotent: a retry after a partial
    /// failure runs it again.
    fn erase<'a>(
        &'a self,
        _person: PersonId,
        _connection: &'a mut PgConnection,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async { Ok(()) })
    }

    /// 1:1 note handover (Nest's `GdprNoteHandover.subjects`): the distinct people the 1:1
    /// notes `author` wrote are about. Runs as the module's role, for every module compiled in,
    /// enabled or not, before any erase hook. A module storing 1:1 notes must implement it and
    /// [`note_handover_reencrypt`](Self::note_handover_reencrypt).
    fn note_handover_subjects<'a>(
        &'a self,
        _author: PersonId,
        _connection: &'a mut PgConnection,
    ) -> ModuleFuture<'a, Result<Vec<PersonId>, ModuleError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// 1:1 note handover (Nest's `GdprNoteHandover.reencrypt`): seals every field of every note
    /// `author` wrote again through `reseal`, and stores each note at once (one transaction per
    /// note): the new ciphertexts, the owner as its author, still archived (read-only); a `None`
    /// field is deleted. Idempotent: a moved note no longer names `author`, so a retry after a
    /// partial failure moves only the rest. `connection` is the module's role, bounded by the
    /// core; propagate a [`ResealError`] unchanged.
    fn note_handover_reencrypt<'a>(
        &'a self,
        _author: PersonId,
        _connection: &'a mut PgConnection,
        _reseal: &'a dyn ResealOneOnOne,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async { Ok(()) })
    }

    /// Handles a core event the manifest declares ([`ModuleManifest::events`]; Nest's
    /// `EventHandler`), with the contract of the manager the core stored with it. A failure is
    /// retried (4 runs in all), so it must be idempotent. The manager was checked when the run
    /// started: a row it inserts for the manager or a person goes through the contract first
    /// (for example [`CoreContract::hold_manager`]), since an erasure may have run meanwhile.
    /// The default fails with [`ModuleError::NoHandler`].
    fn handle_event<'a>(
        &'a self,
        _event: &'a ModuleEvent,
        _core: &'a CoreContract,
        _db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async { Err(ModuleError::NoHandler) })
    }

    /// Runs one of the module's declared jobs ([`ModuleManifest::jobs`]; Nest's `JobHandler`)
    /// with the contract of the manager who queued it: nothing in `data` names the manager. A
    /// failure is retried (4 runs in all), so it must be idempotent. The manager was checked
    /// when the run started: a row it inserts for the manager or a person goes through the
    /// contract first (for example [`CoreContract::hold_manager`]), since an erasure may have
    /// run meanwhile. The default fails with [`ModuleError::NoHandler`].
    fn run_job<'a>(
        &'a self,
        _name: &'a str,
        _data: &'a Map<String, Value>,
        _core: &'a CoreContract,
        _db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async { Err(ModuleError::NoHandler) })
    }

    /// Retention (Nest's `ModulePurge`): deletes the rows older than `older_than` and answers
    /// how many went. Called only when [`ModuleManifest::purge`] is true and the install sets a
    /// retention for the module. Must be idempotent. The default fails: a manifest that sets
    /// `purge` without overriding the hook must not record a silent `deleted=0`.
    fn purge<'a>(
        &'a self,
        _older_than: OffsetDateTime,
        _db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<u64, ModuleError>> {
        Box::pin(async { Err(ModuleError::Other("purge declared without its hook".into())) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn manifest(
        name: &'static str,
        rights: &'static [ModuleRight],
        events: &'static [CoreEvent],
        jobs: &'static [&'static str],
    ) -> ModuleManifest {
        ModuleManifest {
            name,
            version: "0.0.0",
            rights,
            migrations: bosco_db::modules::ModuleMigrations::NONE,
            events,
            jobs,
            purge: false,
        }
    }

    #[test]
    fn checks_the_manifest_as_nest_does() {
        assert_eq!(manifest("notes", &[], &[], &[]).check(), Ok(()));
        assert_eq!(
            manifest("my-notes", &[], &[], &[]).schema(),
            "module_my_notes"
        );
        assert_eq!(
            manifest("Notes", &[], &[], &[]).check(),
            Err("\"Notes\" is not a module name.".to_owned())
        );
        assert_eq!(
            manifest("notes", &[], &[CoreEvent::PersonHandedOver], &[]).check(),
            Err("Module \"notes\" handles events without the \"events:subscribe\" right.".into())
        );
        assert_eq!(
            manifest("notes", &[], &[], &["sync"]).check(),
            Err("Module \"notes\" declares jobs without the \"jobs\" right.".to_owned())
        );
        assert_eq!(
            manifest("notes", &[ModuleRight::Jobs], &[], &["sync", "Bad_Name"]).check(),
            Err("Module \"notes\" has invalid job names: Bad_Name.".to_owned())
        );
    }

    /// A manifest that declares `purge` without the hook fails the purge, never answers a silent
    /// `deleted=0` (Nest cannot declare one without the other).
    #[tokio::test]
    async fn a_declared_purge_without_its_hook_fails() {
        struct Undeclared;
        static MANIFEST: ModuleManifest = ModuleManifest {
            purge: true,
            ..manifest("forgot", &[], &[], &[])
        };
        impl Module for Undeclared {
            fn manifest(&self) -> &'static ModuleManifest {
                &MANIFEST
            }
        }
        let db = ModuleDatabase {
            pool: PgPool::connect_lazy("postgres://user:pass@localhost/none").unwrap(),
        };
        let purged = Undeclared.purge(OffsetDateTime::UNIX_EPOCH, &db).await;
        assert!(
            matches!(purged, Err(ModuleError::Other(_))),
            "default purge: {purged:?}"
        );
    }

    /// The event goes to the enabled modules whose manifest handles it, in their order.
    #[test]
    fn queues_the_event_for_enabled_subscribers_only_in_enabled_order() {
        static PLAIN: ModuleManifest = manifest("plain", &[], &[], &[]);
        static NOTES: ModuleManifest = manifest(
            "notes",
            &[ModuleRight::EventsSubscribe],
            &[CoreEvent::PersonHandedOver],
            &[],
        );
        static CAREER: ModuleManifest = ModuleManifest {
            name: "career",
            ..manifest(
                "notes",
                &[ModuleRight::EventsSubscribe],
                &[CoreEvent::PersonHandedOver],
                &[],
            )
        };
        let queues = crate::module_jobs::person_handed_over_queues([&NOTES, &PLAIN, &CAREER]);
        assert_eq!(queues, ["bosco-module.notes", "bosco-module.career"]);
        let none: [&ModuleManifest; 0] = [];
        assert!(crate::module_jobs::person_handed_over_queues(none).is_empty());
    }
}
