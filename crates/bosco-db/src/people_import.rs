//! The people CSV import (port of `packages/db/src/people-import.ts`).

use std::collections::{HashMap, HashSet};
use std::fmt;

use sqlx::PgPool;
use uuid::Uuid;

use crate::csv::parse_csv;
use crate::people_lock::{PeopleLockError, lock_people_writes};
use crate::{DriverError, violated_constraint};

const REQUIRED_COLUMNS: [&str; 2] = ["display_name", "email"];
const COLUMNS: [&str; 3] = ["display_name", "email", "manager_email"];
const MAX_PROBLEMS_IN_MESSAGE: usize = 20;

/// A valid row of a people CSV, values trimmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeopleCsvRow {
    pub line: usize,
    pub display_name: String,
    pub email: String,
    pub manager_email: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeopleCsvProblem {
    pub line: usize,
    pub message: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PeopleImportResult {
    pub created: usize,
    pub updated: usize,
    pub managers_changed: usize,
}

/// The file was rejected as a whole. Messages name lines and columns, never a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeopleCsvError {
    pub problems: Vec<PeopleCsvProblem>,
}

impl fmt::Display for PeopleCsvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Invalid people CSV, nothing imported:")?;
        for problem in self.problems.iter().take(MAX_PROBLEMS_IN_MESSAGE) {
            write!(f, "\nline {}: {}", problem.line, problem.message)?;
        }
        if self.problems.len() > MAX_PROBLEMS_IN_MESSAGE {
            write!(
                f,
                "\n...and {} more",
                self.problems.len() - MAX_PROBLEMS_IN_MESSAGE
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for PeopleCsvError {}

/// What can go wrong importing a people CSV.
#[derive(Debug, thiserror::Error)]
pub enum PeopleImportError {
    #[error(transparent)]
    Csv(#[from] PeopleCsvError),
    /// The file's attachments would close a cycle of current manager attachments.
    #[error("this change would make people manage each other in a cycle")]
    ManagerCycle,
    #[error(transparent)]
    PeopleLock(#[from] PeopleLockError),
    #[error("database query failed: {0}")]
    Query(DriverError),
}

impl From<sqlx::Error> for PeopleImportError {
    fn from(error: sqlx::Error) -> Self {
        match violated_constraint(&error) {
            Some("manager_attachment_no_cycle") => Self::ManagerCycle,
            _ => Self::Query(error.into()),
        }
    }
}

/// JavaScript's `String.prototype.trim`: Unicode white space and the BOM, but not U+0085.
fn trim(value: &str) -> &str {
    value.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{FEFF}')
}

/// Shape check only: printable ASCII, one @, a dot in the domain. Deliverability is not
/// checked. ASCII only, so Rust's and Postgres' lower() agree on the upsert key.
fn is_email(value: &str) -> bool {
    let allowed = |c: char| matches!(c, '!'..='?' | 'A'..='~');
    let Some((local, domain)) = value.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && local.chars().all(allowed)
        && domain.chars().all(allowed)
        && domain
            .char_indices()
            .any(|(index, c)| c == '.' && index > 0 && index + 1 < domain.len())
}

/// NUL cannot be stored in Postgres text; other control characters have no place in a name.
fn has_control_character(value: &str) -> bool {
    value.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')
}

fn key(email: &str) -> String {
    email.to_lowercase()
}

fn read_header(names: &[String], line: usize) -> Result<(), PeopleCsvError> {
    let known = |name: &String| COLUMNS.contains(&name.as_str());
    let missing = REQUIRED_COLUMNS
        .iter()
        .filter(|required| !names.iter().any(|name| name == *required))
        .map(|name| format!("missing column {name}"));
    // By position: an unknown header cell may be a data row (a file without a header).
    let unknown = names
        .iter()
        .enumerate()
        .filter(|(_, name)| !known(name))
        .map(|(index, _)| format!("unknown column {}", index + 1));
    let repeated = names
        .iter()
        .enumerate()
        .filter(|(index, name)| {
            known(name) && names.iter().position(|n| n == *name) != Some(*index)
        })
        .map(|(_, name)| format!("repeated column {name}"));
    let problems: Vec<PeopleCsvProblem> = missing
        .chain(unknown)
        .chain(repeated)
        .map(|message| PeopleCsvProblem { line, message })
        .collect();
    if problems.is_empty() {
        Ok(())
    } else {
        Err(PeopleCsvError { problems })
    }
}

/// Validates a people CSV without touching the database: a header row with `display_name` and
/// `email`, optionally `manager_email`. Fails with every invalid line at once.
pub fn parse_people_csv(csv_text: &str) -> Result<Vec<PeopleCsvRow>, PeopleCsvError> {
    let records = parse_csv(csv_text).map_err(|error| PeopleCsvError {
        problems: vec![PeopleCsvProblem {
            line: error.line,
            message: error.reason.to_owned(),
        }],
    })?;
    let blank = |fields: &[String]| matches!(fields, [only] if trim(only).is_empty());
    let mut records = records.into_iter().filter(|record| !blank(&record.fields));
    let Some(header) = records.next() else {
        return Err(PeopleCsvError {
            problems: vec![PeopleCsvProblem {
                line: 1,
                message: "the file is empty; expected a header row".to_owned(),
            }],
        });
    };
    let names: Vec<String> = header
        .fields
        .iter()
        .map(|name| trim(name).to_lowercase())
        .collect();
    read_header(&names, header.line)?;

    let mut problems = Vec::new();
    let mut rows = Vec::new();
    let mut first_line_by_email = HashMap::new();
    for record in records {
        let line = record.line;
        if record.fields.len() != names.len() {
            problems.push(PeopleCsvProblem {
                line,
                message: format!(
                    "expected {} fields, found {}",
                    names.len(),
                    record.fields.len()
                ),
            });
            continue;
        }
        let value = |column: &str| {
            names
                .iter()
                .position(|name| name == column)
                .and_then(|index| record.fields.get(index))
                .map_or("", |field| trim(field))
                .to_owned()
        };
        let display_name = value("display_name");
        let email = value("email");
        let manager_email = value("manager_email");
        let mut problem = |message: String| problems.push(PeopleCsvProblem { line, message });

        if display_name.is_empty() {
            problem("display_name is empty".to_owned());
        } else if has_control_character(&display_name) {
            problem("display_name has a control character".to_owned());
        }
        if email.is_empty() {
            problem("email is empty".to_owned());
        } else if !is_email(&email) {
            problem("email is malformed".to_owned());
        }
        if !manager_email.is_empty() && !is_email(&manager_email) {
            problem("manager_email is malformed".to_owned());
        }
        if !email.is_empty() && key(&email) == key(&manager_email) {
            problem("a person cannot be their own manager".to_owned());
        }
        match first_line_by_email.get(&key(&email)) {
            Some(first_line) if !email.is_empty() => {
                problem(format!("email duplicates line {first_line}"));
            }
            _ => {
                first_line_by_email.insert(key(&email), line);
            }
        }
        rows.push(PeopleCsvRow {
            line,
            display_name,
            email,
            manager_email: (!manager_email.is_empty()).then_some(manager_email),
        });
    }
    if problems.is_empty() {
        Ok(rows)
    } else {
        Err(PeopleCsvError { problems })
    }
}

/// Imports people from CSV in one transaction: everything is written or nothing is. Upserts on
/// email (case-insensitive), updating the display name. A non-empty `manager_email` must name
/// someone in the file or the database; a change of manager ends the open attachment and opens
/// a new one, both at the time the import's lock was granted. An empty `manager_email` leaves
/// attachments as they are. A file whose attachments would close a manager cycle fails with
/// [`PeopleImportError::ManagerCycle`].
pub async fn import_people_csv(
    pool: &PgPool,
    csv_text: &str,
) -> Result<PeopleImportResult, PeopleImportError> {
    let rows = parse_people_csv(csv_text)?;
    if rows.is_empty() {
        return Ok(PeopleImportResult::default());
    }
    // Arrays bind as one parameter each, so no parameter cap limits the file here.
    let emails: Vec<String> = rows
        .iter()
        .flat_map(|row| [Some(&row.email), row.manager_email.as_ref()])
        .flatten()
        .map(|email| key(email))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();

    let mut tx = pool.begin().await?;
    // Imports queue behind each other, so each one reads what the previous one committed.
    lock_people_writes(&mut tx).await?;
    // The clock once the lock is held, not now(): an import that began earlier but waited
    // would otherwise end the previous import's attachments before they started.
    let at = sqlx::query_scalar!(r#"select clock_timestamp() as "at!""#)
        .fetch_one(&mut *tx)
        .await?;
    let existing = sqlx::query!(
        r#"select id, lower(email) as "email!", display_name from core.person
           where lower(email) = any($1::text[])"#,
        &emails,
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut id_by_email: HashMap<String, Uuid> = existing
        .iter()
        .map(|row| (row.email.clone(), row.id))
        .collect();
    let file_emails: HashSet<String> = rows.iter().map(|row| key(&row.email)).collect();

    let unknown: Vec<PeopleCsvProblem> = rows
        .iter()
        .filter(|row| {
            row.manager_email
                .as_deref()
                .map(key)
                .is_some_and(|manager| {
                    !file_emails.contains(&manager) && !id_by_email.contains_key(&manager)
                })
        })
        .map(|row| PeopleCsvProblem {
            line: row.line,
            message: "manager_email matches no one in the file or the database".to_owned(),
        })
        .collect();
    if !unknown.is_empty() {
        return Err(PeopleCsvError { problems: unknown }.into());
    }

    let (new_names, new_emails): (Vec<String>, Vec<String>) = rows
        .iter()
        .filter(|row| !id_by_email.contains_key(&key(&row.email)))
        .map(|row| (row.display_name.clone(), row.email.clone()))
        .unzip();
    if !new_names.is_empty() {
        let inserted = sqlx::query!(
            r#"insert into core.person (display_name, email)
               select * from unnest($1::text[], $2::text[])
               returning id, lower(email) as "email!""#,
            &new_names,
            &new_emails,
        )
        .fetch_all(&mut *tx)
        .await?;
        id_by_email.extend(inserted.into_iter().map(|row| (row.email, row.id)));
    }
    let id_of = |email: &str| id_by_email.get(&key(email)).copied();

    let stored_name: HashMap<Uuid, &str> = existing
        .iter()
        .map(|row| (row.id, row.display_name.as_str()))
        .collect();
    let (renamed_ids, renamed_names): (Vec<Uuid>, Vec<String>) = rows
        .iter()
        .filter_map(|row| {
            let id = id_of(&row.email)?;
            let name = stored_name.get(&id)?;
            (*name != row.display_name).then(|| (id, row.display_name.clone()))
        })
        .unzip();
    if !renamed_ids.is_empty() {
        sqlx::query!(
            "update core.person p set display_name = v.display_name, updated_at = now()
             from unnest($1::uuid[], $2::text[]) as v(id, display_name) where p.id = v.id",
            &renamed_ids,
            &renamed_names,
        )
        .execute(&mut *tx)
        .await?;
    }

    let wanted: Vec<(Uuid, Uuid)> = rows
        .iter()
        .filter_map(|row| {
            let manager_id = id_of(row.manager_email.as_deref()?)?;
            Some((id_of(&row.email)?, manager_id))
        })
        .collect();
    let wanted_people: Vec<Uuid> = wanted.iter().map(|(person_id, _)| *person_id).collect();
    let current_manager: HashMap<Uuid, Uuid> = if wanted.is_empty() {
        HashMap::new()
    } else {
        sqlx::query!(
            "select person_id, manager_id from core.manager_attachment
             where person_id = any($1::uuid[]) and ended_at is null",
            &wanted_people,
        )
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .map(|row| (row.person_id, row.manager_id))
        .collect()
    };
    let (changed_people, new_managers): (Vec<Uuid>, Vec<Uuid>) = wanted
        .into_iter()
        .filter(|(person_id, manager_id)| current_manager.get(person_id) != Some(manager_id))
        .unzip();
    if !changed_people.is_empty() {
        // One instant for both: the old period ends exactly where the new begins.
        sqlx::query!(
            "update core.manager_attachment set ended_at = $1, updated_at = now()
             where person_id = any($2::uuid[]) and ended_at is null",
            at,
            &changed_people,
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!(
            "insert into core.manager_attachment (person_id, manager_id, started_at)
             select person_id, manager_id, $3 from unnest($1::uuid[], $2::uuid[])
               as v(person_id, manager_id)",
            &changed_people,
            &new_managers,
            at,
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(PeopleImportResult {
        created: new_names.len(),
        updated: renamed_ids.len(),
        managers_changed: changed_people.len(),
    })
}
