//! The contract's feed fetch (`fetch`): the core makes the HTTP request, behind its SSRF guard.

use super::{ContractError, CoreContract};
use crate::fetch::{FeedValidators, FetchOutcome};
use crate::module::ModuleRight;

impl CoreContract {
    /// GETs the feed at `url` through the core's guarded fetcher (public addresses only, on
    /// every redirect; time, size and redirect limits in [`crate::FeedFetcher`]), conditionally
    /// when `validators` holds the last fetch's. Sends nothing about the install or the manager.
    /// Fails with [`ContractError::Fetch`]. Needs `fetch`.
    pub async fn fetch_feed(
        &self,
        url: &str,
        validators: &FeedValidators,
    ) -> Result<FetchOutcome, ContractError> {
        self.needs(ModuleRight::Fetch)?;
        Ok(self.services.fetcher.fetch(url, validators).await?)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use bosco_db::accounts::CoreGrant;
    use sqlx::PgPool;

    use crate::fetch::FetchError;
    use crate::module::{ModuleManifest, ModuleRight};
    use crate::{ContractError, FeedValidators, ManagerContext, ManagerKeys, ModuleServices};
    use crate::{PersonId, RightsService};

    static WITH_FETCH: ModuleManifest = ModuleManifest {
        name: "fetch-test",
        version: "0.0.0",
        rights: &[ModuleRight::Fetch],
        migrations: bosco_db::modules::ModuleMigrations::NONE,
        events: &[],
        jobs: &[],
        purge: false,
    };

    /// Every other right.
    static WITHOUT_FETCH: ModuleManifest = ModuleManifest {
        rights: &[
            ModuleRight::PeopleRead,
            ModuleRight::Crypto,
            ModuleRight::EventsSubscribe,
            ModuleRight::Jobs,
            ModuleRight::PeopleEmail,
            ModuleRight::Mail,
            ModuleRight::Public,
        ],
        ..WITH_FETCH
    };

    // Neither path reaches the database: the lazy pool never connects.
    #[tokio::test]
    async fn fetch_needs_the_right_and_goes_through_the_guard() {
        let pool = PgPool::connect_lazy("postgres://unused@127.0.0.1:1/unused").unwrap();
        let keys = Arc::new(ManagerKeys::new(pool.clone(), None, CoreGrant::issue()));
        let rights = RightsService::new(pool.clone(), false);
        let services = Arc::new(ModuleServices::new(pool, keys, rights, "EUR".into()));
        let manager = || ManagerContext::new(PersonId(uuid::Uuid::nil()));
        let url = "http://127.0.0.1:1/feed";
        let none = FeedValidators::default();
        let refused = services
            .contract(&WITHOUT_FETCH, manager())
            .fetch_feed(url, &none)
            .await;
        assert!(
            matches!(
                refused,
                Err(ContractError::MissingRight {
                    right: ModuleRight::Fetch,
                    ..
                })
            ),
            "without the right: {refused:?}"
        );
        let guarded = services
            .contract(&WITH_FETCH, manager())
            .fetch_feed(url, &none)
            .await;
        assert!(
            matches!(
                guarded,
                Err(ContractError::Fetch(FetchError::ForbiddenAddress))
            ),
            "the production guard refuses loopback: {guarded:?}"
        );
    }
}
