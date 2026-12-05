//! The environment, read and validated once at startup: a port of `apps/api/src/config/env.ts`
//! (same variables, same defaults, same issue messages in the same order).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use bosco_contract::Mailer;
use bosco_core::is_module_name;
use regex::Regex;
use url::Url;

use crate::auth::issuer::resolve_oidc_issuer;
use crate::trusted_proxies::TrustedProxies;

/// Every variable the socle declares in the environment.
pub const ENV_KEYS: [&str; 21] = [
    "PORT",
    "HOST",
    "WEB_DIST",
    "API_DOCS_ENABLED",
    "ONE_ON_ONE_SHARING",
    "DATABASE_URL",
    "GOOGLE_AUTH_ENABLED",
    "GOOGLE_CLIENT_ID",
    "GOOGLE_CLIENT_SECRET",
    "GOOGLE_WORKSPACE_DOMAIN",
    "PUBLIC_URL",
    "BOSCO_MASTER_KEY_FILE",
    "BOSCO_MODULES",
    "BOSCO_CURRENCY",
    "AUDIT_LOG_RETENTION_DAYS",
    "DEPARTED_PEOPLE_RETENTION_DAYS",
    "MODULE_RETENTION_DAYS",
    "JOB_RETENTION_DAYS",
    "SMTP_URL",
    "SMTP_FROM",
    "TRUSTED_PROXIES",
];

/// The variables only Google sign-in uses: required when it is on, refused when it is off.
pub const GOOGLE_KEYS: [&str; 4] = [
    "GOOGLE_CLIENT_ID",
    "GOOGLE_CLIENT_SECRET",
    "GOOGLE_WORKSPACE_DOMAIN",
    "PUBLIC_URL",
];

/// Upper bound of a retention: a sanity cap, kept from the removed Nest API.
const MAX_RETENTION_DAYS: u32 = 9999;

/// The validated environment. No `Debug`: it holds the database URL and the client secret.
pub struct Env {
    pub port: u16,
    /// Listening address; local mode forces a loopback one. `None`: every interface.
    pub host: Option<String>,
    /// Directory of the built frontend to serve; `None` falls back to `apps/web/dist`.
    pub web_dist: Option<String>,
    /// Serve the OpenAPI document at `/api/docs-json`; off by default.
    pub api_docs_enabled: bool,
    pub one_on_one_sharing: bool,
    pub database_url: String,
    /// Off by default (local mode: one implicit manager, no sign-in); on: Google sign-in.
    pub google_auth_enabled: bool,
    pub google_client_id: Option<String>,
    pub google_client_secret: Option<String>,
    /// Lowercase bare domain: only its accounts may sign in.
    pub google_workspace_domain: Option<String>,
    /// Public origin of the install, no trailing slash.
    pub public_url: Option<String>,
    /// The OIDC issuer: Google, or the test-only stub of `BOSCO_TEST_OIDC_ISSUER`.
    pub oidc_issuer: String,
    pub master_key_file: Option<String>,
    pub modules: Vec<String>,
    pub currency: String,
    pub audit_log_retention_days: Option<u32>,
    pub departed_people_retention_days: Option<u32>,
    pub module_retention_days: BTreeMap<String, u32>,
    pub job_retention_days: u32,
    /// Outbound mail (`SMTP_URL`, `SMTP_FROM`), checked but not connected; `None` when unset.
    pub mailer: Option<Mailer>,
    /// Reverse proxies whose `X-Forwarded-For` the public routes believe; empty by default.
    pub trusted_proxies: TrustedProxies,
}

impl Env {
    /// The install's address for links in mail, no trailing slash: `PUBLIC_URL` in Google
    /// mode; in local mode the loopback address the server listens on (its HOST, forced to a
    /// loopback one, and PORT).
    pub fn app_url(&self) -> String {
        match (self.google_auth_enabled, &self.public_url) {
            (true, Some(public_url)) => public_url.clone(),
            _ => {
                let host = match self.host.as_deref() {
                    None => "localhost".to_owned(),
                    Some(host) if host.contains(':') => format!("[{host}]"),
                    Some(host) => host.to_owned(),
                };
                format!("http://{host}:{}", self.port)
            }
        }
    }
}

/// Every problem found in the environment, in the order the Nest API reports them.
#[derive(Debug, thiserror::Error)]
#[error("Invalid environment: {}", issues.join("; "))]
pub struct EnvValidationError {
    pub issues: Vec<String>,
}

fn is_ascii_decimal(raw: &str) -> bool {
    !raw.is_empty() && raw.bytes().all(|byte| byte.is_ascii_digit())
}

/// Not trimmed, as in Nest: `PORT= 80` is refused.
fn parse_port(raw: Option<&str>, issues: &mut Vec<String>) -> Option<u16> {
    let Some(raw) = raw else { return Some(3000) };
    if !is_ascii_decimal(raw) {
        issues.push("PORT must be a decimal integer".to_owned());
        return None;
    }
    let port = raw.parse::<u16>().ok().filter(|port| *port >= 1);
    if port.is_none() {
        issues.push("PORT must be between 1 and 65535".to_owned());
    }
    port
}

fn parse_optional_path(raw: Option<&str>) -> Option<String> {
    let trimmed = raw.map_or("", str::trim);
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn parse_boolean(key: &str, raw: &str, issues: &mut Vec<String>) -> Option<bool> {
    match raw.to_lowercase().as_str() {
        "" | "false" => Some(false),
        "true" => Some(true),
        _ => {
            issues.push(format!("{key} must be true or false"));
            None
        }
    }
}

/// A day count from 1 to `MAX_RETENTION_DAYS`; `Some(None)` is `off` when allowed.
fn parse_days(raw: &str, allow_off: bool) -> Option<Option<u32>> {
    if allow_off && raw.to_lowercase() == "off" {
        return Some(None);
    }
    if !is_ascii_decimal(raw) {
        return None;
    }
    raw.parse::<u32>()
        .ok()
        .filter(|days| (1..=MAX_RETENTION_DAYS).contains(days))
        .map(Some)
}

/// A retention variable: blank keeps the default; `JOB_RETENTION_DAYS` cannot be off.
fn parse_retention(
    key: &str,
    raw: &str,
    fallback: Option<u32>,
    issues: &mut Vec<String>,
) -> Option<u32> {
    if raw.is_empty() {
        return fallback;
    }
    let allow_off = key != "JOB_RETENTION_DAYS";
    if let Some(days) = parse_days(raw, allow_off) {
        return days;
    }
    let off = if allow_off { " or off" } else { "" };
    issues.push(format!(
        "{key} must be a number of days from 1 to {MAX_RETENTION_DAYS}{off}"
    ));
    fallback
}

/// `name:days` pairs, comma-separated; a module set to off is left out.
fn parse_module_retention(raw: &str, issues: &mut Vec<String>) -> BTreeMap<String, u32> {
    let mut seen = HashSet::new();
    let mut entries = BTreeMap::new();
    for pair in raw
        .split(',')
        .map(str::trim)
        .filter(|pair| !pair.is_empty())
    {
        let parts: Vec<&str> = pair.split(':').map(str::trim).collect();
        let (name, days) = match parts.as_slice() {
            [name] => (*name, parse_days("", true)),
            [name, value] => (*name, parse_days(value, true)),
            _ => ("", None),
        };
        match days {
            Some(days) if is_module_name(name) => {
                if !seen.insert(name) {
                    issues.push(format!(
                        "MODULE_RETENTION_DAYS names \"{name}\" more than once"
                    ));
                } else if let Some(days) = days {
                    entries.insert(name.to_owned(), days);
                }
            }
            _ => issues.push(format!(
                "MODULE_RETENTION_DAYS: \"{pair}\" must be <module>:<days>, \
                 days from 1 to {MAX_RETENTION_DAYS} or off"
            )),
        }
    }
    entries
}

/// Local mode has no sign-in: anyone who reaches the port is the manager, so only this machine
/// may. IP literals only (a name resolves through a file the API does not control), and exactly
/// the two the session guard accepts in `Host`.
fn parse_host(raw: &str, local: bool, issues: &mut Vec<String>) -> Option<String> {
    if !local {
        return (!raw.is_empty()).then(|| raw.to_owned());
    }
    match raw {
        "" => Some("127.0.0.1".to_owned()),
        "127.0.0.1" | "::1" => Some(raw.to_owned()),
        _ => {
            issues.push(
                "HOST must be a loopback address (127.0.0.1 or ::1) while GOOGLE_AUTH_ENABLED \
                 is off"
                    .to_owned(),
            );
            None
        }
    }
}

const LOOPBACK_HOSTS: [&str; 3] = ["localhost", "127.0.0.1", "[::1]"];

fn parse_public_url(raw: &str, issues: &mut Vec<String>) -> Option<String> {
    let Ok(url) = Url::parse(raw) else {
        issues.push("PUBLIC_URL must be an absolute URL".to_owned());
        return None;
    };
    // Session cookies are Secure: plain HTTP only works on the loopback host.
    let loopback = url
        .host_str()
        .is_some_and(|host| LOOPBACK_HOSTS.contains(&host));
    if url.scheme() != "https" && !(url.scheme() == "http" && loopback) {
        issues.push("PUBLIC_URL must use https (plain http only on localhost)".to_owned());
        return None;
    }
    // An empty `?` or `#` counts as none, as in the WHATWG URL `search` and `hash`.
    if url.path() != "/"
        || url.query().is_some_and(|query| !query.is_empty())
        || url.fragment().is_some_and(|fragment| !fragment.is_empty())
        || !url.username().is_empty()
    {
        issues.push("PUBLIC_URL must be an origin, without path, query or credentials".to_owned());
        return None;
    }
    Some(url.origin().ascii_serialization())
}

/// A DNS label: 1 to 63 letters, digits and inner hyphens.
fn is_dns_label(label: &str) -> bool {
    (1..=63).contains(&label.len())
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn parse_domain(raw: &str, issues: &mut Vec<String>) -> Option<String> {
    let domain = raw.to_lowercase();
    if domain.split('.').count() < 2 || !domain.split('.').all(is_dns_label) {
        issues.push("GOOGLE_WORKSPACE_DOMAIN must be a bare domain such as example.com".to_owned());
        return None;
    }
    Some(domain)
}

fn parse_modules(raw: &str, issues: &mut Vec<String>) -> Vec<String> {
    let mut modules: Vec<String> = Vec::new();
    for name in raw
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        if !is_module_name(name) {
            issues.push(format!(
                "BOSCO_MODULES: \"{name}\" is not a module name (lowercase words joined by hyphens)"
            ));
        }
        if !modules.iter().any(|known| known == name) {
            modules.push(name.to_owned());
        }
    }
    modules
}

/// `SMTP_URL` and `SMTP_FROM` go together; neither set: no mail.
fn parse_smtp(url: &str, from: &str, issues: &mut Vec<String>) -> Option<Mailer> {
    match (url.is_empty(), from.is_empty()) {
        (true, true) => None,
        (false, true) => {
            issues.push("SMTP_FROM is required when SMTP_URL is set".to_owned());
            None
        }
        (true, false) => {
            issues.push("SMTP_URL is required when SMTP_FROM is set".to_owned());
            None
        }
        (false, false) => Mailer::new(url, from)
            .map_err(|error| issues.push(error.to_string()))
            .ok(),
    }
}

/// Validates and normalises the environment: every variable the socle declares is checked,
/// malformed values stop the application. Unknown variables are ignored on purpose.
pub fn validate_env(vars: &HashMap<String, String>) -> Result<Env, EnvValidationError> {
    let mut issues = Vec::new();
    let raw = |key: &str| vars.get(key).map(String::as_str);
    let read = |key: &str| raw(key).map_or("", str::trim);

    let port = parse_port(raw("PORT"), &mut issues);
    let api_docs = parse_boolean("API_DOCS_ENABLED", read("API_DOCS_ENABLED"), &mut issues);
    let sharing = parse_boolean(
        "ONE_ON_ONE_SHARING",
        read("ONE_ON_ONE_SHARING"),
        &mut issues,
    );
    let google = parse_boolean(
        "GOOGLE_AUTH_ENABLED",
        read("GOOGLE_AUTH_ENABLED"),
        &mut issues,
    );
    let host = parse_host(read("HOST"), google != Some(true), &mut issues);
    let modules = parse_modules(read("BOSCO_MODULES"), &mut issues);
    let currency = match read("BOSCO_CURRENCY") {
        "" => "EUR",
        value => value,
    };
    if currency.len() != 3 || !currency.bytes().all(|byte| byte.is_ascii_uppercase()) {
        issues.push(
            "BOSCO_CURRENCY must be a three-letter ISO 4217 code in capitals, such as EUR"
                .to_owned(),
        );
    }
    let audit_days = parse_retention(
        "AUDIT_LOG_RETENTION_DAYS",
        read("AUDIT_LOG_RETENTION_DAYS"),
        Some(365),
        &mut issues,
    );
    let departed_days = parse_retention(
        "DEPARTED_PEOPLE_RETENTION_DAYS",
        read("DEPARTED_PEOPLE_RETENTION_DAYS"),
        None,
        &mut issues,
    );
    let module_days = parse_module_retention(read("MODULE_RETENTION_DAYS"), &mut issues);
    let job_days = parse_retention(
        "JOB_RETENTION_DAYS",
        read("JOB_RETENTION_DAYS"),
        Some(7),
        &mut issues,
    )
    .unwrap_or(7);
    let mailer = parse_smtp(read("SMTP_URL"), read("SMTP_FROM"), &mut issues);
    let trusted_proxies = TrustedProxies::parse(read("TRUSTED_PROXIES"))
        .map_err(|issue| issues.push(issue))
        .unwrap_or_default();
    let database_url = read("DATABASE_URL");
    if database_url.is_empty() {
        issues.push("DATABASE_URL is required".to_owned());
    }
    let mut settings: HashMap<&str, &str> = HashMap::new();
    for key in GOOGLE_KEYS {
        let value = read(key);
        if google == Some(true) && value.is_empty() {
            issues.push(format!("{key} is required"));
        } else if google == Some(false) && !value.is_empty() {
            // A silently ignored setting would hide a misconfigured install.
            issues.push(format!(
                "{key} is set but GOOGLE_AUTH_ENABLED is not true: enable it or remove {key}"
            ));
        } else if !value.is_empty() {
            settings.insert(key, value);
        }
    }
    let public_url = settings
        .get("PUBLIC_URL")
        .and_then(|value| parse_public_url(value, &mut issues));
    let domain = settings
        .get("GOOGLE_WORKSPACE_DOMAIN")
        .and_then(|value| parse_domain(value, &mut issues));
    let setting = |key: &str| settings.get(key).map(|value| (*value).to_owned());
    let oidc_issuer = google.and_then(|google| {
        resolve_oidc_issuer(vars, google)
            .map_err(|issue| issues.push(issue))
            .ok()
    });

    match (port, api_docs, sharing, google, oidc_issuer) {
        (Some(port), Some(api_docs), Some(sharing), Some(google), Some(oidc_issuer))
            if issues.is_empty() =>
        {
            Ok(Env {
                port,
                host,
                web_dist: parse_optional_path(raw("WEB_DIST")),
                api_docs_enabled: api_docs,
                one_on_one_sharing: sharing,
                database_url: database_url.to_owned(),
                google_auth_enabled: google,
                google_client_id: setting("GOOGLE_CLIENT_ID"),
                google_client_secret: setting("GOOGLE_CLIENT_SECRET"),
                google_workspace_domain: domain,
                public_url,
                oidc_issuer,
                master_key_file: parse_optional_path(raw("BOSCO_MASTER_KEY_FILE")),
                modules,
                currency: currency.to_owned(),
                audit_log_retention_days: audit_days,
                departed_people_retention_days: departed_days,
                module_retention_days: module_days,
                job_retention_days: job_days,
                mailer,
                trusted_proxies,
            })
        }
        _ => Err(EnvValidationError { issues }),
    }
}

/// One assignment of a `.env` file: the `LINE` pattern of Node's dotenv 16 (`lib/main.js`),
/// with `\w` spelled ASCII as in JavaScript.
const DOTENV_LINE: &str = r#"(?m)(?:^|^)\s*(?:export\s+)?([A-Za-z0-9_.-]+)(?:\s*=\s*?|:\s+?)(\s*'(?:\\'|[^'])*'|\s*"(?:\\"|[^"])*"|\s*`(?:\\`|[^`])*`|[^#\r\n]+)?\s*(?:#.*)?(?:$|$)"#;

static DOTENV_PATTERN: LazyLock<Result<Regex, regex::Error>> =
    LazyLock::new(|| Regex::new(DOTENV_LINE));

/// Parses a `.env` file as Node's dotenv does: no `$VAR` expansion, quotes removed, `\n` and
/// `\r` expanded in double quotes only, lines that do not match skipped.
pub fn parse_dotenv(source: &str) -> Result<HashMap<String, String>, regex::Error> {
    let pattern = DOTENV_PATTERN.as_ref().map_err(Clone::clone)?;
    // JavaScript's `\s` skips a byte order mark (Windows editors write one); Rust's does not.
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let source = source.replace("\r\n", "\n").replace('\r', "\n");
    let mut vars = HashMap::new();
    for line in pattern.captures_iter(&source) {
        let Some(key) = line.get(1) else { continue };
        let raw = line.get(2).map_or("", |value| value.as_str().trim());
        let quote = raw
            .chars()
            .next()
            .filter(|first| matches!(first, '\'' | '"' | '`'));
        let value = match quote {
            Some(quote) if raw.len() >= 2 && raw.ends_with(quote) => {
                raw.get(1..raw.len() - 1).unwrap_or_default()
            }
            _ => raw,
        };
        let value = if quote == Some('"') {
            value.replace("\\n", "\n").replace("\\r", "\r")
        } else {
            value.to_owned()
        };
        vars.insert(key.as_str().to_owned(), value);
    }
    Ok(vars)
}

/// Reads the optional `.env` file at `path`, then validates it merged under `process`: a
/// variable already set in the process environment wins, as with Nest's dotenv. A missing file
/// is normal (most deployments have none).
pub fn load_env_from(
    path: &Path,
    process: impl IntoIterator<Item = (String, String)>,
) -> Result<Env, EnvValidationError> {
    let unreadable = |error: &dyn std::fmt::Display| EnvValidationError {
        issues: vec![format!("could not read .env file: {error}")],
    };
    let mut vars = match std::fs::read(path) {
        Ok(bytes) => parse_dotenv(&String::from_utf8_lossy(&bytes)).map_err(|e| unreadable(&e))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
        Err(error) => return Err(unreadable(&error)),
    };
    vars.extend(process);
    validate_env(&vars)
}

#[cfg(test)]
mod tests;
