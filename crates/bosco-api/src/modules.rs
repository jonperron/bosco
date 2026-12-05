//! The modules compiled into this image (port of `apps/api/src/modules/registry.ts`,
//! `modules.module.ts` and `modules.controller.ts`): the fixed registry, `BOSCO_MODULES`
//! resolution, the startup checks, `GET /api/modules`, and the enabled modules' routes mounted
//! under `/api/modules/<name>` behind the manager check, each request handed its
//! [`CoreContract`](bosco_contract::CoreContract).

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::{Extension, Request};
use axum::middleware::{Next, from_fn_with_state};
use axum::routing::get;
use axum::{Json, Router};
use bosco_contract::{ErasureModules, Module, ModuleDatabase, ModuleRight, ModuleServices};
use bosco_core::ModuleSetupError;
use serde::Serialize;
use utoipa::ToSchema;

use crate::config::EnvValidationError;
use crate::session::{AuthState, Manager};
use crate::trusted_proxies::TrustedProxies;

/// Every module compiled into this image; `BOSCO_MODULES` picks among them. Static on purpose:
/// no module code is ever loaded from outside the build. This is the source registry: a module
/// may exist in Rust only (Nest's `registry.ts` must be a subset, see the test below); a new one
/// also mounts its document in `openapi::document`.
pub static REGISTERED_MODULES: &[&dyn Module] = &[
    &bosco_module_career::CAREER,
    &bosco_module_example_notes::EXAMPLE_NOTES,
];

/// The modules `BOSCO_MODULES` enables, in its order.
#[derive(Clone)]
pub struct EnabledModules {
    /// Every name, as `GET /api/modules` lists them.
    pub names: Vec<String>,
    /// The Rust modules among them, each with its own database.
    pub hosted: Vec<(&'static dyn Module, ModuleDatabase)>,
    /// What the GDPR erasure runs: every registered module, enabled or not. `None` (no database
    /// URL) mounts no erase route.
    pub erasure: Option<Arc<ErasureModules>>,
}

/// The registered modules `names` enables, in its order (Nest's `resolveEnabledModules`), after
/// Nest's manifest checks. An unknown name stops the application.
pub fn resolve_enabled_modules(
    registered: &[&'static dyn Module],
    names: &[String],
) -> Result<Vec<&'static dyn Module>, EnvValidationError> {
    let is_registered = |name: &str| registered.iter().any(|m| m.manifest().name == name);
    let unknown: Vec<&str> = names
        .iter()
        .map(String::as_str)
        .filter(|name| !is_registered(name))
        .collect();
    if !unknown.is_empty() {
        let known: Vec<&str> = registered.iter().map(|m| m.manifest().name).collect();
        return Err(EnvValidationError {
            issues: vec![format!(
                "BOSCO_MODULES names unknown modules: {} (registered: {})",
                unknown.join(", "),
                known.join(", ")
            )],
        });
    }
    let issues: Vec<String> = registered
        .iter()
        .filter_map(|m| m.manifest().check().err())
        .collect();
    if !issues.is_empty() {
        return Err(EnvValidationError { issues });
    }
    Ok(names
        .iter()
        .filter_map(|name| registered.iter().find(|m| m.manifest().name == name))
        .copied()
        .collect())
}

/// Each module `MODULE_RETENTION_DAYS` names must be compiled in and declare a purge hook
/// (Nest's `assertModuleRetention`): a silently ignored setting would hide a misconfigured
/// install.
pub fn assert_module_retention(
    registered: &[&'static dyn Module],
    retention: &BTreeMap<String, u32>,
) -> Result<(), EnvValidationError> {
    let unusable: Vec<&str> = retention
        .keys()
        .map(String::as_str)
        .filter(|name| {
            !registered
                .iter()
                .any(|m| m.manifest().name == *name && m.manifest().purge)
        })
        .collect();
    if unusable.is_empty() {
        return Ok(());
    }
    Err(EnvValidationError {
        issues: vec![format!(
            "MODULE_RETENTION_DAYS names modules that have no purge hook: {}",
            unusable.join(", ")
        )],
    })
}

/// An enabled module that declares `mail` needs `SMTP_URL` and `SMTP_FROM`: refused at startup
/// rather than dropping its mails.
pub fn assert_module_mail(
    enabled: &[&'static dyn Module],
    mail_configured: bool,
) -> Result<(), EnvValidationError> {
    if mail_configured {
        return Ok(());
    }
    let issues: Vec<String> = enabled
        .iter()
        .map(|m| m.manifest())
        .filter(|manifest| manifest.rights.contains(&ModuleRight::Mail))
        .map(|manifest| {
            format!(
                "Module \"{}\" declares the \"mail\" right: set SMTP_URL and SMTP_FROM",
                manifest.name
            )
        })
        .collect();
    if issues.is_empty() {
        Ok(())
    } else {
        Err(EnvValidationError { issues })
    }
}

impl EnabledModules {
    /// Gives each enabled Rust module its database, connected as its own role (lazy), and the
    /// erasure every `registered` module (Nest's erasure runs every module compiled in).
    pub fn new(
        names: Vec<String>,
        registered: &[&'static dyn Module],
        enabled: &[&'static dyn Module],
        database_url: &str,
    ) -> Result<Self, ModuleSetupError> {
        let connect = |modules: &[&'static dyn Module]| {
            modules
                .iter()
                .map(|module| Ok((*module, bosco_core::module_database(database_url, *module)?)))
                .collect::<Result<Vec<_>, ModuleSetupError>>()
        };
        let hosted = connect(enabled)?;
        let erasure = ErasureModules::new(database_url, connect(registered)?)?;
        Ok(Self {
            names,
            hosted,
            erasure: Some(Arc::new(erasure)),
        })
    }

    /// Only names: no Rust module is enabled.
    pub fn names_only(names: Vec<String>) -> Self {
        Self {
            names,
            hosted: Vec::new(),
            erasure: None,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct EnabledModulesResponse {
    /// Names of the modules BOSCO_MODULES enables, so the app shows their screens.
    pub enabled: Vec<String>,
}

/// `GET /api/modules`, every enabled module's routes, and the public routes of those with the
/// `public` right. A disabled module is not mounted: its routes answer 404 like any unknown path.
pub fn router(
    auth: AuthState,
    services: Arc<ModuleServices>,
    modules: EnabledModules,
    trusted_proxies: &TrustedProxies,
) -> Router {
    let mut router = Router::new()
        .route("/api/modules", get(list))
        .layer(Extension(Arc::new(modules.names)))
        .with_state(auth.clone())
        .merge(crate::public_modules::router(
            &auth.mode,
            trusted_proxies,
            &modules.hosted,
        ));
    for (module, db) in modules.hosted {
        let manifest = module.manifest();
        let services = Arc::clone(&services);
        // The core's checks run first: session, origin, write limit, linked person; then the
        // request carries the contract of this module for that manager.
        let with_contract = move |Manager(manager): Manager, mut request: Request, next: Next| {
            let contract = services.contract(manifest, manager);
            request.extensions_mut().insert(contract);
            next.run(request)
        };
        // `layer`, not `route_layer`: a module's own fallback must not skip these checks.
        let routes = module
            .routes(db)
            .layer(from_fn_with_state(auth.clone(), with_contract));
        router = router.nest(&format!("/api/modules/{}", manifest.name), routes);
    }
    router
}

#[utoipa::path(
    get,
    path = "/api/modules",
    operation_id = "ModulesController_list",
    tag = "Modules",
    security(("cookie" = [])),
    responses(
        (status = 200, description = "", body = EnabledModulesResponse),
        (status = 401, description = "No valid session."),
        (status = 403, description = "Not sent by the app itself, or the account is linked \
            to no person."),
    ),
)]
pub async fn list(
    _manager: Manager,
    Extension(names): Extension<Arc<Vec<String>>>,
) -> Json<EnabledModulesResponse> {
    Json(EnabledModulesResponse {
        enabled: names.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use bosco_contract::ModuleManifest;

    struct Declared(&'static ModuleManifest);

    impl Module for Declared {
        fn manifest(&self) -> &'static ModuleManifest {
            self.0
        }
    }

    /// Erasure only reaches compiled modules: one Nest still registers but Rust does not compile
    /// would keep its data after an erase, so every Nest module must be registered here. Rust is
    /// the source: modules only Rust serves are allowed.
    #[test]
    fn the_nest_registry_is_part_of_the_registered_modules() {
        let registry = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../apps/api/src/modules/registry.ts",
        ))
        .unwrap();
        let nest: Vec<&str> = registry
            .split("from '@bosco/module-")
            .skip(1)
            .filter_map(|rest| rest.split('\'').next())
            .filter(|name| *name != "sdk")
            .collect();
        assert!(!nest.is_empty(), "no module import found in registry.ts");
        let missing: Vec<&str> = nest
            .into_iter()
            .filter(|name| {
                !REGISTERED_MODULES
                    .iter()
                    .any(|m| m.manifest().name == *name)
            })
            .collect();
        assert!(
            missing.is_empty(),
            "registry.ts modules missing from REGISTERED_MODULES: {missing:?}"
        );
    }

    const fn manifest(name: &'static str, purge: bool) -> ModuleManifest {
        ModuleManifest {
            name,
            version: "0.0.0",
            rights: &[],
            migrations: bosco_contract::ModuleMigrations::NONE,
            events: &[],
            jobs: &[],
            purge,
        }
    }

    static NOTES: Declared = Declared(&manifest("notes", true));
    static PLAIN: Declared = Declared(&manifest("plain", false));
    static REGISTERED: [&dyn Module; 2] = [&NOTES, &PLAIN];

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn resolves_bosco_modules_in_its_order_as_nest() {
        let enabled = resolve_enabled_modules(&REGISTERED, &names(&["plain", "notes"]));
        let enabled: Vec<&str> = enabled.unwrap().iter().map(|m| m.manifest().name).collect();
        assert_eq!(enabled, ["plain", "notes"], "BOSCO_MODULES order");
        // No module is served by Nest any more (lot R5 step 4c): an unregistered name is refused.
        let unknown = resolve_enabled_modules(&REGISTERED, &names(&["notes", "career", "gone"]));
        assert_eq!(
            unknown.err().unwrap().issues,
            ["BOSCO_MODULES names unknown modules: career, gone (registered: notes, plain)"]
        );
    }

    #[test]
    fn refuses_a_bad_manifest_at_startup() {
        static BAD: Declared = Declared(&manifest("Bad", false));
        let refused = resolve_enabled_modules(&[&BAD], &[]);
        assert_eq!(
            refused.err().unwrap().issues,
            ["\"Bad\" is not a module name."]
        );
    }

    #[test]
    fn retention_needs_a_compiled_module_with_a_purge_hook() {
        let retention = |pairs: &[&str]| -> BTreeMap<String, u32> {
            pairs.iter().map(|name| ((*name).to_owned(), 30)).collect()
        };
        assert!(assert_module_retention(&REGISTERED, &retention(&["notes"])).is_ok());
        let refused =
            assert_module_retention(&REGISTERED, &retention(&["career", "plain", "notes"]));
        assert_eq!(
            refused.err().unwrap().issues,
            ["MODULE_RETENTION_DAYS names modules that have no purge hook: career, plain"]
        );
    }

    #[test]
    fn a_module_with_the_mail_right_needs_smtp() {
        static MAILS: Declared = Declared(&ModuleManifest {
            rights: &[ModuleRight::Mail],
            ..manifest("mails", false)
        });
        let enabled: [&dyn Module; 2] = [&MAILS, &PLAIN];
        assert!(
            assert_module_mail(&enabled, true).is_ok(),
            "SMTP configured"
        );
        assert!(
            assert_module_mail(&[&PLAIN], false).is_ok(),
            "no module mails"
        );
        assert_eq!(
            assert_module_mail(&enabled, false).err().unwrap().issues,
            ["Module \"mails\" declares the \"mail\" right: set SMTP_URL and SMTP_FROM"]
        );
    }
}
