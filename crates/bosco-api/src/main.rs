//! Composition root: loads the environment once, then listens. A port of `apps/api/src/main.ts`
//! for what lot R4 step 1 covers (config, health, web distribution, security headers, logs).

use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use bosco_api::app::{AppOptions, build_app_with_services, resolve_web_dist};
use bosco_api::auth::GoogleSignIn;
use bosco_api::auth::issuer::GOOGLE_ISSUER;
use bosco_api::config::{Env, EnvValidationError, load_env_from};
use bosco_api::jobs::{start_job_runner, stop_on};
use bosco_api::logging::init_logging;
use bosco_api::modules::{
    EnabledModules, REGISTERED_MODULES, assert_module_mail, assert_module_retention,
    resolve_enabled_modules,
};
use bosco_api::serve::{HEADER_READ_TIMEOUT, SHUTDOWN_GRACE, serve};
use bosco_api::session::{AuthMode, AuthState, WriteLimiter};
use bosco_contract::{PgPool, RightsService, local_manager_identity};
use bosco_core::accounts::{AccountError, upsert_account_from_oidc};
use bosco_core::{
    DbError, MasterKeyStartupError, ModuleSetupError, connect, load_master_key, local_rights,
    migrate, set_up_modules,
};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::TcpListener;
use tracing::{error, info, warn};

mod healthcheck;
mod rotate_master_key;

#[derive(Debug, thiserror::Error)]
enum StartupError {
    #[error(transparent)]
    Env(#[from] EnvValidationError),
    #[error("could not resolve WEB_DIST: {0}")]
    WebDist(std::io::Error),
    #[error("could not set up the OIDC client: {0}")]
    Oidc(#[from] openidconnect::reqwest::Error),
    #[error("could not listen on port {port}: {source}")]
    Listen { port: u16, source: std::io::Error },
    #[error("could not open the database: {0}")]
    Database(#[from] DbError),
    #[error("PUBLIC_URL is not set: Google sign-in needs it")]
    NoPublicUrl,
    #[error("could not set the modules up: {0}")]
    Modules(#[from] ModuleSetupError),
    #[error("could not create the local manager's account: {0}")]
    LocalAccount(#[from] AccountError),
    #[error(transparent)]
    MasterKey(#[from] MasterKeyStartupError),
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    if let Some(("rotate-master-key", rest)) = args.split_first().map(|(c, r)| (c.as_str(), r)) {
        return rotate_master_key::main(rest);
    }
    if args.first().is_some_and(|command| command == "healthcheck") {
        return healthcheck::main();
    }
    init_logging();
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(source) => {
            error!("could not start the async runtime: {source}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(StartupError::Env(invalid)) => {
            for issue in invalid.issues {
                error!("{issue}");
            }
            ExitCode::FAILURE
        }
        Err(other) => {
            error!("{other}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), StartupError> {
    // Non-UTF-8 values stay present (lossy): validation then reports them like any bad value.
    let process = std::env::vars_os().map(|(key, value)| {
        (
            key.to_string_lossy().into_owned(),
            value.to_string_lossy().into_owned(),
        )
    });
    let env = load_env_from(Path::new(".env"), process)?;
    if env.api_docs_enabled {
        warn!("API_DOCS_ENABLED: the Swagger UI is not ported yet; /api/docs-json is served");
    }
    let web_dist = resolve_web_dist(env.web_dist.as_deref()).map_err(StartupError::WebDist)?;
    let enabled = resolve_enabled_modules(REGISTERED_MODULES, &env.modules)?;
    assert_module_retention(REGISTERED_MODULES, &env.module_retention_days)?;
    assert_module_mail(&enabled, env.mailer.is_some())?;
    let auth = connect_auth(&env).await?;
    // After the core migrations, as Nest's startEnabledModules.
    set_up_modules(&auth.pool, &env.database_url, REGISTERED_MODULES, &enabled).await?;
    let modules = EnabledModules::new(
        env.modules.clone(),
        REGISTERED_MODULES,
        &enabled,
        &env.database_url,
    )?;
    // After the migrations: an unreadable file or a rotated-away key refuses startup.
    let master_key = load_master_key(
        &auth.pool,
        env.master_key_file.as_deref().map(std::ffi::OsStr::new),
    )
    .await?;
    let jobs_modules = modules.clone();
    let (app, core) = build_app_with_services(AppOptions {
        version: env!("CARGO_PKG_VERSION"),
        web_dist,
        api_docs: env.api_docs_enabled,
        google: google_sign_in(&env, &auth.pool)?,
        auth: Some(auth),
        modules,
        currency: env.currency.clone(),
        master_key,
        mailer: env.mailer.clone(),
        trusted_proxies: env.trusted_proxies.clone(),
        public_url: env.app_url(),
    });
    let listener = listen(&env).await.map_err(|source| StartupError::Listen {
        port: env.port,
        source,
    })?;
    // Local mode forces a loopback HOST; its container (compose profile `local`) shares the
    // host's network, so that loopback is the machine's own and nothing else reaches it.
    let shown = match env.host.as_deref() {
        None => "localhost".to_owned(),
        Some(host) if host.contains(':') => format!("[{host}]"),
        Some(host) => host.to_owned(),
    };
    let mode = if env.google_auth_enabled {
        "Google sign-in"
    } else {
        "local mode"
    };
    info!(
        "Bosco API listening on http://{shown}:{}/api ({mode})",
        env.port
    );
    let runner = core.map(|core| start_job_runner(&env, core, &jobs_modules, REGISTERED_MODULES));
    // One signal for both: the HTTP drain and the runner's stop run side by side, within
    // Docker's 10 s stop grace, and both end before the pools close (dropped on return).
    let (stopping, stopped) = tokio::sync::watch::channel(false);
    let signal = async move {
        shutdown_signal().await;
        stopping.send_replace(true);
    };
    let http = serve(listener, app, signal, HEADER_READ_TIMEOUT, SHUTDOWN_GRACE);
    match runner {
        Some(runner) => {
            tokio::join!(http, stop_on(stopped, runner));
        }
        None => http.await,
    }
    Ok(())
}

/// Opens the pool and migrates (advisory-locked: instances starting together queue); in local
/// mode, creates the local manager if missing (idempotent), as Nest's `main.ts` did.
async fn connect_auth(env: &Env) -> Result<AuthState, StartupError> {
    let pool = connect(&env.database_url).await?;
    migrate(&pool).await?;
    let sharing = env.one_on_one_sharing;
    // Fail closed: Google mode without its origin never falls back to local mode.
    let (mode, rights) = match (env.google_auth_enabled, env.public_url.as_ref()) {
        (true, Some(public_url)) => (
            AuthMode::Google {
                public_url: public_url.clone(),
            },
            RightsService::new(pool.clone(), sharing),
        ),
        (true, None) => return Err(StartupError::NoPublicUrl),
        (false, _) => {
            let account = upsert_account_from_oidc(&pool, &local_manager_identity()).await?;
            (
                AuthMode::Local { account },
                local_rights(pool.clone(), sharing),
            )
        }
    };
    Ok(AuthState {
        mode,
        rights,
        pool,
        write_limiter: Arc::new(WriteLimiter::default()),
    })
}

/// Google mode's sign-in, on the sessions' pool; `None` in local mode.
fn google_sign_in(env: &Env, pool: &PgPool) -> Result<Option<GoogleSignIn>, StartupError> {
    if !env.google_auth_enabled {
        return Ok(None);
    }
    let (Some(client_id), Some(client_secret), Some(domain), Some(public_url)) = (
        env.google_client_id.clone(),
        env.google_client_secret.clone(),
        env.google_workspace_domain.clone(),
        env.public_url.clone(),
    ) else {
        // validate_env requires all four in Google mode.
        return Ok(None);
    };
    if env.oidc_issuer != GOOGLE_ISSUER {
        warn!(
            "Test OIDC issuer override: signing in through {}, not Google",
            env.oidc_issuer
        );
    }
    let sign_in = GoogleSignIn::new(
        env.oidc_issuer.clone(),
        client_id,
        client_secret,
        domain,
        public_url,
        pool.clone(),
    )?;
    Ok(Some(sign_in))
}

/// `HOST` when set (a name resolves); else every interface, IPv6 first like Node, IPv4 when the
/// machine has no IPv6.
async fn listen(env: &Env) -> std::io::Result<TcpListener> {
    if let Some(host) = env.host.as_deref() {
        return TcpListener::bind((host, env.port)).await;
    }
    // Node's wildcard: `::` taking IPv4 too (IPV6_V6ONLY off, whatever the OS default), else
    // plain `0.0.0.0` when IPv6 is unavailable. A port in use or denied is the answer.
    match bind_dual_stack(env.port) {
        Err(error)
            if !matches!(
                error.kind(),
                ErrorKind::AddrInUse | ErrorKind::PermissionDenied
            ) =>
        {
            warn!("no dual-stack IPv6 listener ({error}): listening on IPv4 only");
            let any_v4 = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), env.port);
            TcpListener::bind(any_v4).await
        }
        bound => bound,
    }
}

fn bind_dual_stack(port: u16) -> std::io::Result<TcpListener> {
    let socket = Socket::new(Domain::IPV6, Type::STREAM, Some(Protocol::TCP))?;
    socket.set_only_v6(false)?;
    #[cfg(unix)]
    socket.set_reuse_address(true)?;
    socket.bind(&SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), port).into())?;
    socket.listen(1024)?;
    socket.set_nonblocking(true)?;
    TcpListener::from_std(socket.into())
}

/// Ctrl-C or SIGTERM (docker stop) ends the server once in-flight requests finish.
async fn shutdown_signal() {
    let interrupt = async {
        if let Err(source) = tokio::signal::ctrl_c().await {
            error!("could not listen for Ctrl-C: {source}");
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(source) => {
                error!("could not listen for SIGTERM: {source}");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = interrupt => {}
        () = terminate => {}
    }
}
