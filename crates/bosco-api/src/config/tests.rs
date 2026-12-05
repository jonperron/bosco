use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use super::{Env, EnvValidationError, load_env_from, validate_env};

const DATABASE_URL: &str = "postgres://bosco:bosco@localhost:5432/bosco_test";

fn vars(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    let mut map: HashMap<String, String> = pairs
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect();
    map.entry("DATABASE_URL".to_owned())
        .or_insert_with(|| DATABASE_URL.to_owned());
    map
}

fn google(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    let mut map = vars(&[
        ("GOOGLE_AUTH_ENABLED", "true"),
        ("GOOGLE_CLIENT_ID", "client-id"),
        ("GOOGLE_CLIENT_SECRET", "client-secret"),
        ("GOOGLE_WORKSPACE_DOMAIN", "example.test"),
        ("PUBLIC_URL", "https://bosco.example.test"),
    ]);
    for (key, value) in pairs {
        map.insert((*key).to_owned(), (*value).to_owned());
    }
    map
}

fn valid(map: &HashMap<String, String>) -> Env {
    match validate_env(map) {
        Ok(env) => env,
        Err(error) => panic!("expected a valid environment, got: {error}"),
    }
}

fn issues(map: &HashMap<String, String>) -> Vec<String> {
    match validate_env(map) {
        Ok(_) => panic!("expected an invalid environment"),
        Err(EnvValidationError { issues }) => issues,
    }
}

fn single_issue(map: &HashMap<String, String>) -> String {
    let found = issues(map);
    assert_eq!(found.len(), 1, "expected one issue, got {found:?}");
    found.into_iter().next().unwrap_or_default()
}

#[test]
fn defaults_apply_when_only_the_database_is_set() {
    let env = valid(&vars(&[]));
    assert_eq!(env.port, 3000);
    assert_eq!(env.host.as_deref(), Some("127.0.0.1"));
    assert_eq!(env.web_dist, None);
    assert!(!env.api_docs_enabled);
    assert!(!env.one_on_one_sharing);
    assert_eq!(env.database_url, DATABASE_URL);
    assert!(!env.google_auth_enabled);
    assert_eq!(env.google_client_id, None);
    assert_eq!(env.google_client_secret, None);
    assert_eq!(env.google_workspace_domain, None);
    assert_eq!(env.public_url, None);
    assert_eq!(env.master_key_file, None);
    assert!(env.modules.is_empty());
    assert_eq!(env.currency, "EUR");
    assert_eq!(env.audit_log_retention_days, Some(365));
    assert_eq!(env.departed_people_retention_days, None);
    assert!(env.module_retention_days.is_empty());
    assert_eq!(env.job_retention_days, 7);
}

#[test]
fn database_url_is_required() {
    let mut map = vars(&[]);
    map.remove("DATABASE_URL");
    assert_eq!(single_issue(&map), "DATABASE_URL is required");
    assert_eq!(
        single_issue(&vars(&[("DATABASE_URL", "  ")])),
        "DATABASE_URL is required"
    );
}

#[test]
fn port_accepts_a_decimal_in_range() {
    assert_eq!(valid(&vars(&[("PORT", "8080")])).port, 8080);
    assert_eq!(valid(&vars(&[("PORT", "65535")])).port, 65535);
}

#[test]
fn port_refuses_non_decimal_and_out_of_range_values() {
    for raw in ["abc", "", " 80", "8.5", "-1"] {
        assert_eq!(
            single_issue(&vars(&[("PORT", raw)])),
            "PORT must be a decimal integer",
            "PORT={raw:?}"
        );
    }
    for raw in ["0", "65536", "99999999999999999999999"] {
        assert_eq!(
            single_issue(&vars(&[("PORT", raw)])),
            "PORT must be between 1 and 65535",
            "PORT={raw:?}"
        );
    }
}

#[test]
fn booleans_accept_true_and_false_in_any_case() {
    let env = valid(&vars(&[
        ("API_DOCS_ENABLED", " TRUE "),
        ("ONE_ON_ONE_SHARING", "true"),
    ]));
    assert!(env.api_docs_enabled);
    assert!(env.one_on_one_sharing);
    assert!(!valid(&vars(&[("API_DOCS_ENABLED", "False")])).api_docs_enabled);
}

#[test]
fn booleans_refuse_other_words() {
    assert_eq!(
        single_issue(&vars(&[("API_DOCS_ENABLED", "yes")])),
        "API_DOCS_ENABLED must be true or false"
    );
    assert_eq!(
        single_issue(&vars(&[("ONE_ON_ONE_SHARING", "1")])),
        "ONE_ON_ONE_SHARING must be true or false"
    );
}

#[test]
fn local_mode_forces_a_loopback_host() {
    assert_eq!(
        valid(&vars(&[("HOST", " ")])).host.as_deref(),
        Some("127.0.0.1")
    );
    assert_eq!(
        valid(&vars(&[("HOST", "::1")])).host.as_deref(),
        Some("::1")
    );
    assert_eq!(
        valid(&vars(&[("HOST", " 127.0.0.1 ")])).host.as_deref(),
        Some("127.0.0.1")
    );
}

#[test]
fn local_mode_refuses_a_non_loopback_host() {
    for raw in ["0.0.0.0", "localhost", "127.0.0.2", "192.168.1.10"] {
        assert_eq!(
            single_issue(&vars(&[("HOST", raw)])),
            "HOST must be a loopback address (127.0.0.1 or ::1) while GOOGLE_AUTH_ENABLED is off",
            "HOST={raw:?}"
        );
    }
}

#[test]
fn an_invalid_google_flag_keeps_the_loopback_rule() {
    let found = issues(&vars(&[
        ("GOOGLE_AUTH_ENABLED", "maybe"),
        ("HOST", "0.0.0.0"),
    ]));
    assert_eq!(
        found,
        [
            "GOOGLE_AUTH_ENABLED must be true or false",
            "HOST must be a loopback address (127.0.0.1 or ::1) while GOOGLE_AUTH_ENABLED is off",
        ]
    );
}

#[test]
fn google_mode_takes_any_host_and_every_interface_by_default() {
    assert_eq!(valid(&google(&[])).host, None);
    assert_eq!(
        valid(&google(&[("HOST", "0.0.0.0")])).host.as_deref(),
        Some("0.0.0.0")
    );
}

#[test]
fn google_mode_reads_and_normalises_its_settings() {
    let env = valid(&google(&[
        ("GOOGLE_WORKSPACE_DOMAIN", "Example.TEST"),
        ("PUBLIC_URL", "https://Bosco.Example.test/"),
    ]));
    assert!(env.google_auth_enabled);
    assert_eq!(env.google_client_id.as_deref(), Some("client-id"));
    assert_eq!(env.google_client_secret.as_deref(), Some("client-secret"));
    assert_eq!(env.google_workspace_domain.as_deref(), Some("example.test"));
    assert_eq!(
        env.public_url.as_deref(),
        Some("https://bosco.example.test")
    );
}

#[test]
fn google_mode_requires_every_google_key() {
    let found = issues(&vars(&[("GOOGLE_AUTH_ENABLED", "true")]));
    assert_eq!(
        found,
        [
            "GOOGLE_CLIENT_ID is required",
            "GOOGLE_CLIENT_SECRET is required",
            "GOOGLE_WORKSPACE_DOMAIN is required",
            "PUBLIC_URL is required",
        ]
    );
}

#[test]
fn local_mode_refuses_a_google_key() {
    assert_eq!(
        single_issue(&vars(&[("GOOGLE_CLIENT_ID", "client-id")])),
        "GOOGLE_CLIENT_ID is set but GOOGLE_AUTH_ENABLED is not true: \
         enable it or remove GOOGLE_CLIENT_ID"
    );
}

#[test]
fn public_url_accepts_https_and_loopback_http() {
    for (raw, origin) in [
        ("https://bosco.example.test", "https://bosco.example.test"),
        (
            "https://bosco.example.test:8443/",
            "https://bosco.example.test:8443",
        ),
        ("http://localhost:3000", "http://localhost:3000"),
        ("http://127.0.0.1:3000", "http://127.0.0.1:3000"),
        ("http://[::1]:3000", "http://[::1]:3000"),
        (
            "https://bosco.example.test/?#",
            "https://bosco.example.test",
        ),
    ] {
        let env = valid(&google(&[("PUBLIC_URL", raw)]));
        assert_eq!(
            env.public_url.as_deref(),
            Some(origin),
            "PUBLIC_URL={raw:?}"
        );
    }
}

#[test]
fn public_url_refuses_relative_insecure_and_non_origin_values() {
    let cases = [
        ("not a url", "PUBLIC_URL must be an absolute URL"),
        ("/relative", "PUBLIC_URL must be an absolute URL"),
        (
            "http://bosco.example.test",
            "PUBLIC_URL must use https (plain http only on localhost)",
        ),
        (
            "ftp://bosco.example.test",
            "PUBLIC_URL must use https (plain http only on localhost)",
        ),
        (
            "https://bosco.example.test/app",
            "PUBLIC_URL must be an origin, without path, query or credentials",
        ),
        (
            "https://bosco.example.test/?q=1",
            "PUBLIC_URL must be an origin, without path, query or credentials",
        ),
        (
            "https://bosco.example.test/#top",
            "PUBLIC_URL must be an origin, without path, query or credentials",
        ),
        (
            "https://user@bosco.example.test",
            "PUBLIC_URL must be an origin, without path, query or credentials",
        ),
    ];
    for (raw, issue) in cases {
        assert_eq!(
            single_issue(&google(&[("PUBLIC_URL", raw)])),
            issue,
            "PUBLIC_URL={raw:?}"
        );
    }
}

#[test]
fn workspace_domain_refuses_anything_but_a_bare_domain() {
    let long_label = "a".repeat(64);
    let long = format!("{long_label}.test");
    for raw in [
        "example",
        "-bad.test",
        "bad-.test",
        "a..test",
        "exa mple.test",
        long.as_str(),
    ] {
        assert_eq!(
            single_issue(&google(&[("GOOGLE_WORKSPACE_DOMAIN", raw)])),
            "GOOGLE_WORKSPACE_DOMAIN must be a bare domain such as example.com",
            "GOOGLE_WORKSPACE_DOMAIN={raw:?}"
        );
    }
    let max_label = "a".repeat(63);
    let accepted = format!("{max_label}.b-c.test");
    let env = valid(&google(&[("GOOGLE_WORKSPACE_DOMAIN", &accepted)]));
    assert_eq!(
        env.google_workspace_domain.as_deref(),
        Some(accepted.as_str())
    );
}

#[test]
fn modules_are_trimmed_and_deduplicated_in_order() {
    let env = valid(&vars(&[(
        "BOSCO_MODULES",
        " career, example-notes,,career ",
    )]));
    assert_eq!(env.modules, ["career", "example-notes"]);
}

#[test]
fn modules_refuse_a_malformed_name() {
    assert_eq!(
        single_issue(&vars(&[("BOSCO_MODULES", "career,Example_Notes")])),
        "BOSCO_MODULES: \"Example_Notes\" is not a module name (lowercase words joined by hyphens)"
    );
}

#[test]
fn currency_must_be_three_capitals() {
    assert_eq!(valid(&vars(&[("BOSCO_CURRENCY", " CHF ")])).currency, "CHF");
    for raw in ["chf", "EURO", "E1R"] {
        assert_eq!(
            single_issue(&vars(&[("BOSCO_CURRENCY", raw)])),
            "BOSCO_CURRENCY must be a three-letter ISO 4217 code in capitals, such as EUR",
            "BOSCO_CURRENCY={raw:?}"
        );
    }
}

#[test]
fn retentions_take_days_or_off() {
    let env = valid(&vars(&[
        ("AUDIT_LOG_RETENTION_DAYS", "off"),
        ("DEPARTED_PEOPLE_RETENTION_DAYS", "OFF"),
        ("JOB_RETENTION_DAYS", "9999"),
    ]));
    assert_eq!(env.audit_log_retention_days, None);
    assert_eq!(env.departed_people_retention_days, None);
    assert_eq!(env.job_retention_days, 9999);
    let env = valid(&vars(&[
        ("AUDIT_LOG_RETENTION_DAYS", "30"),
        ("DEPARTED_PEOPLE_RETENTION_DAYS", "1"),
    ]));
    assert_eq!(env.audit_log_retention_days, Some(30));
    assert_eq!(env.departed_people_retention_days, Some(1));
}

#[test]
fn retentions_refuse_out_of_range_values_and_job_retention_refuses_off() {
    for raw in ["0", "10000", "-3", "1.5", "never", "99999999999999999999"] {
        assert_eq!(
            single_issue(&vars(&[("AUDIT_LOG_RETENTION_DAYS", raw)])),
            "AUDIT_LOG_RETENTION_DAYS must be a number of days from 1 to 9999 or off",
            "AUDIT_LOG_RETENTION_DAYS={raw:?}"
        );
    }
    assert_eq!(
        single_issue(&vars(&[("DEPARTED_PEOPLE_RETENTION_DAYS", "0")])),
        "DEPARTED_PEOPLE_RETENTION_DAYS must be a number of days from 1 to 9999 or off"
    );
    assert_eq!(
        single_issue(&vars(&[("JOB_RETENTION_DAYS", "off")])),
        "JOB_RETENTION_DAYS must be a number of days from 1 to 9999"
    );
}

#[test]
fn module_retention_reads_name_days_pairs() {
    let env = valid(&vars(&[(
        "MODULE_RETENTION_DAYS",
        " career : 30 , example-notes:off, ",
    )]));
    assert_eq!(
        env.module_retention_days,
        BTreeMap::from([("career".to_owned(), 30)])
    );
}

#[test]
fn module_retention_refuses_malformed_pairs_and_repeats() {
    let malformed = |pair: &str| {
        format!(
            "MODULE_RETENTION_DAYS: \"{pair}\" must be <module>:<days>, days from 1 to 9999 or off"
        )
    };
    for pair in ["career", "career:30:1", "Career:30", "career:0", ":30"] {
        assert_eq!(
            single_issue(&vars(&[("MODULE_RETENTION_DAYS", pair)])),
            malformed(pair),
            "MODULE_RETENTION_DAYS={pair:?}"
        );
    }
    assert_eq!(
        single_issue(&vars(&[("MODULE_RETENTION_DAYS", "career:1,career:off")])),
        "MODULE_RETENTION_DAYS names \"career\" more than once"
    );
}

#[test]
fn optional_paths_are_trimmed_or_none() {
    let env = valid(&vars(&[
        ("WEB_DIST", " /srv/web "),
        ("BOSCO_MASTER_KEY_FILE", "/k"),
    ]));
    assert_eq!(env.web_dist.as_deref(), Some("/srv/web"));
    assert_eq!(env.master_key_file.as_deref(), Some("/k"));
    let env = valid(&vars(&[("WEB_DIST", "  "), ("BOSCO_MASTER_KEY_FILE", "")]));
    assert_eq!(env.web_dist, None);
    assert_eq!(env.master_key_file, None);
}

#[test]
fn every_issue_is_reported_in_order() {
    let mut map = vars(&[("PORT", "x"), ("BOSCO_CURRENCY", "eur")]);
    map.remove("DATABASE_URL");
    let error = match validate_env(&map) {
        Ok(_) => panic!("expected an invalid environment"),
        Err(error) => error,
    };
    assert_eq!(
        error.to_string(),
        "Invalid environment: PORT must be a decimal integer; BOSCO_CURRENCY must be a \
         three-letter ISO 4217 code in capitals, such as EUR; DATABASE_URL is required"
    );
}

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bosco-api-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_env_file_fills_gaps_and_the_process_environment_wins() {
    let dir = scratch_dir("dotenv");
    let file = dir.join(".env");
    std::fs::write(
        &file,
        "DATABASE_URL=postgres://u:pa$word@file/db\nPORT=4000\nnot a line\n",
    )
    .unwrap();
    let process = [("PORT".to_owned(), "5000".to_owned())];
    let env = match load_env_from(&file, process) {
        Ok(env) => env,
        Err(error) => panic!("{error}"),
    };
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        env.database_url, "postgres://u:pa$word@file/db",
        "no $ expansion"
    );
    assert_eq!(env.port, 5000);
}

#[test]
fn the_env_file_is_parsed_like_node_dotenv() {
    let source = "# comment\r\nexport A=pa$word${B}\nB = 'single $X' # note\nC=\"line\\none\"\n\
                  D=`tick`\nE: colon\nF=unquoted # trailing\nG=\n";
    let parsed = super::parse_dotenv(source).unwrap();
    let get = |key: &str| parsed.get(key).map(String::as_str);
    assert_eq!(get("A"), Some("pa$word${B}"), "no $ expansion");
    assert_eq!(get("B"), Some("single $X"));
    assert_eq!(get("C"), Some("line\none"), "double quotes expand \\n");
    assert_eq!(get("D"), Some("tick"));
    assert_eq!(get("E"), Some("colon"));
    assert_eq!(get("F"), Some("unquoted"));
    assert_eq!(get("G"), Some(""));
    assert_eq!(parsed.len(), 7, "{parsed:?}");
}

#[test]
fn the_env_file_keeps_its_first_line_after_a_byte_order_mark() {
    let parsed = super::parse_dotenv("\u{feff}DATABASE_URL=postgres://x/db\nPORT=1\n").unwrap();
    assert_eq!(
        parsed.get("DATABASE_URL").map(String::as_str),
        Some("postgres://x/db")
    );
}

#[test]
fn a_missing_env_file_is_normal() {
    let file = scratch_dir("dotenv-missing").join("absent.env");
    let process = [("DATABASE_URL".to_owned(), DATABASE_URL.to_owned())];
    assert!(load_env_from(&file, process).is_ok());
}

#[test]
fn an_unreadable_env_file_stops_the_start() {
    let dir = scratch_dir("dotenv-dir");
    let process = [("DATABASE_URL".to_owned(), DATABASE_URL.to_owned())];
    let found = match load_env_from(&dir, process) {
        Ok(_) => panic!("a directory is not a readable .env file"),
        Err(EnvValidationError { issues }) => issues,
    };
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(found.len(), 1);
    assert!(
        found[0].starts_with("could not read .env file: "),
        "{found:?}"
    );
}

#[cfg(not(feature = "test-issuer"))]
#[test]
fn a_set_test_oidc_issuer_stops_a_build_without_the_feature() {
    let stub = ("BOSCO_TEST_OIDC_ISSUER", "http://127.0.0.1:4100");
    let issue = single_issue(&google(&[stub, ("NODE_ENV", "test")]));
    assert!(issue.contains("this build does not support"), "{issue}");
}

#[cfg(feature = "test-issuer")]
#[test]
fn the_oidc_issuer_is_google_unless_the_test_override_passes_its_guard() {
    assert_eq!(
        valid(&google(&[])).oidc_issuer,
        "https://accounts.google.com"
    );
    let stub = ("BOSCO_TEST_OIDC_ISSUER", "http://127.0.0.1:4100");
    let accepted = valid(&google(&[stub, ("NODE_ENV", "test")]));
    assert_eq!(accepted.oidc_issuer, "http://127.0.0.1:4100");
    assert!(single_issue(&google(&[stub])).contains("needs NODE_ENV=test"));
    let local = vars(&[stub, ("NODE_ENV", "test")]);
    assert!(single_issue(&local).contains("GOOGLE_AUTH_ENABLED is not true"));
}

#[test]
fn smtp_url_and_from_go_together_and_need_tls() {
    assert!(valid(&vars(&[])).mailer.is_none(), "no SMTP: no mailer");
    let both = vars(&[
        ("SMTP_URL", "smtps://user:pass@mail.example.test:465"),
        ("SMTP_FROM", "Bosco <bosco@example.test>"),
    ]);
    assert!(valid(&both).mailer.is_some(), "both set");
    assert_eq!(
        single_issue(&vars(&[("SMTP_URL", "smtps://mail.example.test")])),
        "SMTP_FROM is required when SMTP_URL is set"
    );
    assert_eq!(
        single_issue(&vars(&[("SMTP_FROM", "bosco@example.test")])),
        "SMTP_URL is required when SMTP_FROM is set"
    );
    let plaintext = single_issue(&vars(&[
        ("SMTP_URL", "smtp://user:s3cret@mail.example.test:25"),
        ("SMTP_FROM", "bosco@example.test"),
    ]));
    assert!(
        plaintext.starts_with("SMTP_URL must use TLS"),
        "{plaintext}"
    );
    assert!(
        !plaintext.contains("s3cret"),
        "the password is never echoed"
    );
}

#[test]
fn trusted_proxies_default_to_none_and_an_invalid_one_stops_startup() {
    use crate::trusted_proxies::TrustedProxies;
    assert_eq!(valid(&vars(&[])).trusted_proxies, TrustedProxies::default());
    assert_eq!(
        valid(&vars(&[("TRUSTED_PROXIES", " ")])).trusted_proxies,
        TrustedProxies::default()
    );
    let set = valid(&vars(&[("TRUSTED_PROXIES", "172.17.0.1/32, fd00::/8")]));
    assert!(set.trusted_proxies.contains("172.17.0.1".parse().unwrap()));
    assert!(set.trusted_proxies.contains("fd00::1".parse().unwrap()));
    assert_eq!(
        single_issue(&vars(&[("TRUSTED_PROXIES", "172.17.0.1, proxy")])),
        "TRUSTED_PROXIES: \"proxy\" is not an IP address or CIDR range \
         (such as 172.17.0.1/32 or fd00::/8)"
    );
}

#[test]
fn app_url_is_public_url_in_google_mode_and_the_loopback_address_in_local_mode() {
    let google = valid(&google(&[("PORT", "4000")]));
    assert_eq!(
        google.app_url(),
        "https://bosco.example.test",
        "Google mode"
    );
    let local = valid(&vars(&[("PORT", "4000")]));
    assert_eq!(local.app_url(), "http://127.0.0.1:4000", "local mode");
    let ipv6 = valid(&vars(&[("HOST", "::1")]));
    assert_eq!(
        ipv6.app_url(),
        "http://[::1]:3000",
        "local mode, IPv6 loopback"
    );
}
