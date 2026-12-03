//! `bosco-api rotate-master-key`: the operator command of
//! `apps/api/src/crypto/rotate-master-key.command.ts`, same arguments, output and exit codes.
//! Rewraps every stored manager key from the old master key file to the new one, against the
//! database of `DATABASE_URL`. Never prints key material.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::process::ExitCode;

use bosco_api::config::parse_dotenv;
use bosco_contract::{
    DEFAULT_ROTATION_BATCH_SIZE, MasterKeyRotationError, load_master_key_from_file,
    rotate_master_key_at,
};

const USAGE: &str =
    "usage: rotate-master-key --old-key-file <path> --new-key-file <path> [--batch-size <n>]";

struct Options {
    old_file: String,
    new_file: String,
    batch_size: u32,
    database_url: String,
}

/// Node `parseArgs` (strict, no positionals) over the three string options.
fn parse(argv: &[String], env: &HashMap<String, String>) -> Result<Options, String> {
    let mut values: HashMap<&str, String> = HashMap::new();
    let mut args = argv.iter();
    while let Some(arg) = args.next() {
        let Some(option) = arg.strip_prefix("--").filter(|option| !option.is_empty()) else {
            return Err(if arg.starts_with('-') && arg != "-" {
                format!("Unknown option '{arg}'")
            } else {
                format!(
                    "Unexpected argument '{arg}'. This command does not take positional arguments"
                )
            });
        };
        let (name, inline) = match option.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (option, None),
        };
        if !["old-key-file", "new-key-file", "batch-size"].contains(&name) {
            return Err(format!("Unknown option '--{name}'"));
        }
        let value = match inline {
            Some(value) => value,
            None => args
                .next()
                .filter(|value| !value.starts_with('-'))
                .cloned()
                .ok_or_else(|| format!("Option '--{name} <value>' argument missing"))?,
        };
        values.insert(name, value);
    }
    let old_file = values.remove("old-key-file").unwrap_or_default();
    let new_file = values.remove("new-key-file").unwrap_or_default();
    if old_file.is_empty() || new_file.is_empty() {
        return Err("both key files are required".to_owned());
    }
    // shortcut: plain decimal only, where Node's Number() also takes "1e2" or "0x10".
    let batch_size = match values.remove("batch-size") {
        None => DEFAULT_ROTATION_BATCH_SIZE,
        Some(text) => text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|size| *size >= 1)
            .ok_or("--batch-size must be a positive integer")?,
    };
    let database_url = env
        .get("DATABASE_URL")
        .filter(|url| !url.is_empty())
        .ok_or("DATABASE_URL is not set")?
        .clone();
    Ok(Options {
        old_file,
        new_file,
        batch_size,
        database_url,
    })
}

/// Our own errors carry fixed text; a database error shows its code only.
fn describe(error: &MasterKeyRotationError) -> String {
    match error {
        MasterKeyRotationError::Query(_) | MasterKeyRotationError::Connect(_) => {
            match error.database_code() {
                Some(code) => format!("database or connection error (code {code})"),
                None => "unexpected error".to_owned(),
            }
        }
        other => other.to_string(),
    }
}

async fn rotate(options: &Options) -> Result<String, String> {
    let load = |path: &str| {
        load_master_key_from_file(Some(OsStr::new(path))).map_err(|error| error.to_string())
    };
    let old_key = load(&options.old_file)?;
    let new_key = load(&options.new_file)?;
    let result = rotate_master_key_at(
        &options.database_url,
        &old_key,
        &new_key,
        options.batch_size,
    )
    .await
    .map_err(|error| describe(&error))?;
    Ok(format!(
        "Master key rotated: {} rewrapped, {} already under the new key. Restart the API with \
         the new key file.",
        result.rewrapped, result.already_current
    ))
}

/// Runs the command: 0 done, 1 failed (run it again with the same files to resume), 2 bad
/// usage. `out` and `err` take whole lines.
pub async fn run(
    argv: &[String],
    env: &HashMap<String, String>,
    out: &mut dyn FnMut(&str),
    err: &mut dyn FnMut(&str),
) -> u8 {
    let options = match parse(argv, env) {
        Ok(options) => options,
        Err(message) => {
            err(&format!("{message}\n{USAGE}"));
            return 2;
        }
    };
    match rotate(&options).await {
        Ok(line) => {
            out(&line);
            0
        }
        Err(reason) => {
            err(&format!(
                "Rotation failed: {reason}. Keep the API stopped and run the command again with \
                 the same files to resume."
            ));
            1
        }
    }
}

/// The optional `.env` of the working directory, as `pnpm rotate-master-key` reads the root one.
fn dotenv() -> Result<HashMap<String, String>, String> {
    match std::fs::read_to_string(".env") {
        Ok(source) => parse_dotenv(&source).map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(error) => Err(format!("cannot read .env: {}", error.kind())),
    }
}

/// The process entry point: environment as Node's `--env-file-if-exists=.env` gives it (the
/// process environment wins over the file).
pub fn main(argv: &[String]) -> ExitCode {
    let mut env = match dotenv() {
        Ok(env) => env,
        Err(message) => {
            eprintln!("{message}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    env.extend(std::env::vars_os().map(|(key, value)| {
        (
            key.to_string_lossy().into_owned(),
            value.to_string_lossy().into_owned(),
        )
    }));
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("Rotation failed: could not start the async runtime ({error}).");
            return ExitCode::from(1);
        }
    };
    let code = runtime.block_on(run(
        argv,
        &env,
        &mut |line| println!("{line}"),
        &mut |line| eprintln!("{line}"),
    ));
    ExitCode::from(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn exit_code(argv: &[&str], database_url: Option<&str>) -> (u8, String) {
        let argv: Vec<String> = argv.iter().map(|arg| (*arg).to_owned()).collect();
        let env: HashMap<String, String> = database_url
            .map(|url| ("DATABASE_URL".to_owned(), url.to_owned()))
            .into_iter()
            .collect();
        let mut lines = Vec::new();
        let mut errors = Vec::new();
        let code = run(
            &argv,
            &env,
            &mut |line| lines.push(line.to_owned()),
            &mut |line| errors.push(line.to_owned()),
        )
        .await;
        (code, [lines, errors].concat().join("\n"))
    }

    const URL: Option<&str> = Some("postgres://bosco@127.0.0.1:1/bosco");

    #[tokio::test]
    async fn bad_usage_exits_2_with_the_usage_line() {
        let cases: [(&[&str], Option<&str>, &str); 7] = [
            (&[], URL, "both key files are required"),
            (&["--old-key-file", "a"], URL, "both key files are required"),
            (
                &["--old-key-file", "a", "--new-key-file"],
                URL,
                "argument missing",
            ),
            (
                &["--old-key-file=a", "--new-key-file=b", "--batch-size", "0"],
                URL,
                "positive",
            ),
            (
                &["--old-key-file=a", "--new-key-file=b", "--batch-size=x"],
                URL,
                "positive",
            ),
            (
                &["--old-key-file=a", "--new-key-file=b", "--verbose"],
                URL,
                "Unknown option",
            ),
            (
                &["--old-key-file=a", "--new-key-file=b"],
                None,
                "DATABASE_URL is not set",
            ),
        ];
        for (argv, url, expected) in cases {
            let (code, output) = exit_code(argv, url).await;
            assert_eq!(code, 2, "{argv:?} is bad usage");
            assert!(output.contains(expected), "{argv:?}: {output}");
            assert!(output.ends_with(USAGE), "{argv:?} prints the usage line");
        }
        let (code, output) = exit_code(&["a", "--old-key-file=a"], URL).await;
        assert_eq!(
            (code, output.contains("positional")),
            (2, true),
            "positional"
        );
    }

    #[tokio::test]
    async fn a_failure_exits_1_and_says_how_to_resume() {
        let missing = "/nonexistent/bosco-master.key";
        let (code, output) =
            exit_code(&["--old-key-file", missing, "--new-key-file", missing], URL).await;
        assert_eq!(code, 1, "unreadable key file: {output}");
        assert!(output.starts_with("Rotation failed: "), "{output}");
        assert!(
            output.ends_with("again with the same files to resume."),
            "{output}"
        );
    }

    #[tokio::test]
    async fn an_unreachable_database_exits_1_without_driver_text() {
        let dir = std::env::temp_dir().join(format!("bosco-rotate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (old_file, new_file) = (dir.join("old.key"), dir.join("new.key"));
        std::fs::write(&old_file, "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=").unwrap();
        std::fs::write(&new_file, "ICEiIyQlJicoKSorLC0uLzAxMjM0NTY3ODk6Ozw9Pj8=").unwrap();
        let argv = [
            "--old-key-file",
            old_file.to_str().unwrap(),
            "--new-key-file",
            new_file.to_str().unwrap(),
        ];
        let (code, output) = exit_code(&argv, URL).await;
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(code, 1, "{output}");
        // No SQLSTATE to show, and never the driver's text (it may hold parameters).
        assert_eq!(
            output,
            "Rotation failed: unexpected error. Keep the API stopped and run the command again \
             with the same files to resume."
        );
    }
}
