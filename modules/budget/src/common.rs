//! What every budget route shares: the team checks (a team the manager does not own answers 404,
//! as a missing one), the write transaction held against erasure, the error bodies, and the
//! field rules of the request bodies and queries.

use bosco_contract::axum::Json;
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::http::header::RETRY_AFTER;
use bosco_contract::axum::response::{IntoResponse, Response};
use bosco_contract::http::{HttpError, JsonFields, hyphenated_uuid};
use bosco_contract::{ContractTeam, CoreContract, ManagerHold, ModuleError, TeamId};
use serde::Serialize;
use serde_json::{Map, Value, json};
use sqlx::{PgPool, Postgres, Transaction};
use time::{Date, Month};
use utoipa::ToSchema;
use uuid::Uuid;

/// Amounts are integer cents below this bound (10^12 cents).
pub const CENTS_BOUND: i64 = 1_000_000_000_000;
pub const FIRST_YEAR: i32 = 2000;
pub const LAST_YEAR: i32 = 2100;
pub const NAME_MAX_LENGTH: usize = 200;

pub fn coded(status: StatusCode, code: &str, message: &str) -> Response {
    let body = json!({ "statusCode": status.as_u16(), "code": code, "message": message });
    (status, Json(body)).into_response()
}

pub fn team_not_found() -> Response {
    coded(
        StatusCode::NOT_FOUND,
        "team_not_found",
        "No such team of yours.",
    )
}

pub fn database(error: sqlx::Error) -> Response {
    ModuleError::from(error).into_response()
}

pub fn invalid(message: &str) -> Response {
    HttpError::InvalidBody(vec![message.to_owned()]).into_response()
}

/// The team, if the manager owns it; else 404 `team_not_found`, whether or not it exists.
pub async fn owned_team(core: &CoreContract, team: Uuid) -> Result<ContractTeam, Response> {
    let teams = core.teams().await.map_err(IntoResponse::into_response)?;
    teams
        .into_iter()
        .find(|owned| owned.id == TeamId(team))
        .ok_or_else(team_not_found)
}

/// The ids of every team the manager owns: a row of any other team is none of theirs.
pub async fn owned_team_ids(core: &CoreContract) -> Result<Vec<Uuid>, Response> {
    let teams = core.teams().await.map_err(IntoResponse::into_response)?;
    Ok(teams.into_iter().map(|team| team.id.0).collect())
}

/// Seconds a write waits for the people lock, and tells a client to wait before it retries.
const PEOPLE_LOCK_SECONDS: u64 = 5;

/// A write transaction no erasure can outlive: it holds the core's people lock shared (an
/// erasure takes it exclusively), so the manager's erasure cannot commit while it runs and the
/// `manager_id` it writes cannot land after that erasure. 401 once the manager is erased, 503
/// while a people write holds the lock.
pub async fn begin_write(
    core: &CoreContract,
    db: &PgPool,
) -> Result<Transaction<'static, Postgres>, Response> {
    let mut tx = db.begin().await.map_err(database)?;
    // The lock wait answers 503 first; the statement bound stays above it.
    for bound in [
        "set local lock_timeout = '5s'",
        "set local statement_timeout = '10s'",
    ] {
        sqlx::query(bound)
            .execute(&mut *tx)
            .await
            .map_err(database)?;
    }
    match core
        .hold_manager(&mut tx)
        .await
        .map_err(IntoResponse::into_response)?
    {
        ManagerHold::Held => Ok(tx),
        ManagerHold::Gone => Err(coded(
            StatusCode::UNAUTHORIZED,
            "manager_gone",
            "Your account no longer exists.",
        )),
        ManagerHold::Busy => {
            let body = json!({
                "statusCode": 503,
                "code": "people_writes_busy",
                "message": "Another people write is in progress; try again shortly.",
            });
            let retry = [(RETRY_AFTER, PEOPLE_LOCK_SECONDS.to_string())];
            Err((StatusCode::SERVICE_UNAVAILABLE, retry, Json(body)).into_response())
        }
    }
}

/// The `Retry-After` header: whole seconds, a plain `integer`, as the other modules declare it.
pub struct RetryAfter;

impl utoipa::PartialSchema for RetryAfter {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::Schema> {
        utoipa::openapi::ObjectBuilder::new()
            .schema_type(utoipa::openapi::Type::Integer)
            .into()
    }
}

impl ToSchema for RetryAfter {}

/// The fields of a create body, unknown ones refused.
pub fn create_fields(fields: &JsonFields, known: &[&str]) -> Result<Map<String, Value>, Response> {
    let unknown = fields.unknown(known);
    if !unknown.is_empty() {
        return Err(HttpError::InvalidBody(unknown).into_response());
    }
    Ok(known
        .iter()
        .filter_map(|&name| Some((name.to_owned(), fields.get(name)?.clone())))
        .collect())
}

/// A change body's own rules, checked before any lock: unknown fields and `teamId` are refused.
pub fn check_change(fields: &JsonFields, known: &[&str]) -> Result<(), Response> {
    let mut messages = fields.unknown(known);
    if fields.get("teamId").is_some() {
        messages.push("teamId cannot be changed".to_owned());
    }
    match messages.is_empty() {
        true => Ok(()),
        false => Err(HttpError::InvalidBody(messages).into_response()),
    }
}

/// A change body over the `current` row (as its response shows it): the fields it gives replace
/// the current ones, so the result checks as a whole.
pub fn changed_fields(
    fields: &JsonFields,
    known: &[&str],
    current: &impl Serialize,
) -> Result<Map<String, Value>, Response> {
    let Ok(Value::Object(mut merged)) = serde_json::to_value(current) else {
        return Err(HttpError::Internal.into_response());
    };
    for &name in known {
        if let Some(value) = fields.get(name) {
            merged.insert(name.to_owned(), value.clone());
        }
    }
    Ok(merged)
}

/// The messages collected while parsing a body, as a 400, or the parsed value.
pub fn checked<T>(messages: Vec<String>, value: Option<T>) -> Result<T, Response> {
    match value {
        Some(value) if messages.is_empty() => Ok(value),
        _ => Err(HttpError::InvalidBody(messages).into_response()),
    }
}

/// A trimmed text of `min` (0 or 1) to `max` characters, without NUL (Postgres text holds none).
pub fn text(field: &str, value: Option<&Value>, min: usize, max: usize) -> Result<String, String> {
    let text = match value {
        Some(Value::String(text)) => text.trim(),
        None if min == 0 => "",
        _ => return Err(format!("{field} must be a string")),
    };
    if text.contains('\0') {
        Err(format!("{field} must not contain NUL characters"))
    } else if text.chars().count() < min {
        Err(format!("{field} should not be empty"))
    } else if text.chars().count() > max {
        Err(format!(
            "{field} must be shorter than or equal to {max} characters"
        ))
    } else {
        Ok(text.to_owned())
    }
}

/// Integer cents, from 0 to below 10^12.
pub fn cents(field: &str, value: Option<&Value>) -> Result<i64, String> {
    value
        .and_then(Value::as_i64)
        .filter(|cents| (0..CENTS_BOUND).contains(cents))
        .ok_or_else(|| format!("{field} must be an integer from 0 to below {CENTS_BOUND}"))
}

/// An integer from `min` to `max`, both included.
pub fn integer(field: &str, value: Option<&Value>, min: i32, max: i32) -> Result<i32, String> {
    value
        .and_then(Value::as_i64)
        .and_then(|number| i32::try_from(number).ok())
        .filter(|number| (min..=max).contains(number))
        .ok_or_else(|| format!("{field} must be an integer from {min} to {max}"))
}

pub fn year(value: Option<&Value>) -> Result<i32, String> {
    integer("year", value, FIRST_YEAR, LAST_YEAR)
}

/// One of `choices`.
pub fn choice(field: &str, value: Option<&Value>, choices: &[&str]) -> Result<String, String> {
    value
        .and_then(Value::as_str)
        .filter(|text| choices.contains(text))
        .map(str::to_owned)
        .ok_or_else(|| format!("{field} must be one of: {}", choices.join(", ")))
}

pub fn team_id(value: Option<&Value>) -> Result<Uuid, String> {
    value
        .and_then(Value::as_str)
        .and_then(hyphenated_uuid)
        .ok_or_else(|| "teamId must be a UUID".to_owned())
}

/// A `YYYY-MM-DD` date from year 2000 to 2100.
pub fn day(field: &str, value: Option<&Value>) -> Result<Date, String> {
    value
        .and_then(Value::as_str)
        .and_then(parse_day)
        .ok_or_else(|| {
            format!("{field} must be a date, YYYY-MM-DD, from {FIRST_YEAR} to {LAST_YEAR}")
        })
}

/// A `YYYY-MM` month from year 2000 to 2100, as its first day.
pub fn month(field: &str, value: Option<&Value>) -> Result<Date, String> {
    value
        .and_then(Value::as_str)
        .and_then(|text| parse_day(&format!("{text}-01")).filter(|_| text.len() == 7))
        .ok_or_else(|| {
            format!("{field} must be a month, YYYY-MM, from {FIRST_YEAR} to {LAST_YEAR}")
        })
}

/// Keeps a valid field's value; appends a broken field's message.
pub fn keep<T>(messages: &mut Vec<String>, field: Result<T, String>) -> Option<T> {
    field.map_err(|message| messages.push(message)).ok()
}

/// `YYYY-MM-DD`, digits only, a real calendar day from year 2000 to 2100.
pub fn parse_day(text: &str) -> Option<Date> {
    let bytes = text.as_bytes();
    let shaped = bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    if !shaped {
        return None;
    }
    let year = text
        .get(0..4)?
        .parse()
        .ok()
        .filter(|year| (FIRST_YEAR..=LAST_YEAR).contains(year))?;
    let month = Month::try_from(text.get(5..7)?.parse::<u8>().ok()?).ok()?;
    let day = text.get(8..10)?.parse().ok()?;
    Date::from_calendar_date(year, month, day).ok()
}

/// `YYYY-MM-DD`.
pub fn show_day(date: Date) -> String {
    format!("{}-{:02}", show_month(date), date.day())
}

/// `YYYY-MM`.
pub fn show_month(date: Date) -> String {
    format!("{:04}-{:02}", date.year(), u8::from(date.month()))
}

/// The `team` and `year` query of a list: a team id and a year from 2000 to 2100.
pub fn team_year(team: Option<&str>, year: Option<&str>) -> Result<(Uuid, i32), Response> {
    let team = team.and_then(hyphenated_uuid);
    let year = year
        .filter(|text| text.len() == 4 && text.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|text| text.parse().ok())
        .filter(|year| (FIRST_YEAR..=LAST_YEAR).contains(year));
    match (team, year) {
        (Some(team), Some(year)) => Ok((team, year)),
        _ => Err(invalid("give team (a UUID) and year (from 2000 to 2100)")),
    }
}

/// The first day of `year` and of the year after, the bounds of a dated row's year.
pub fn year_bounds(year: i32) -> Result<(Date, Date), Response> {
    let first = |year| Date::from_calendar_date(year, Month::January, 1);
    match (first(year), first(year + 1)) {
        (Ok(start), Ok(end)) => Ok((start, end)),
        _ => Err(invalid("year must be from 2000 to 2100")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_trimmed_and_bounded() {
        let value = json!("  Editor ");
        assert_eq!(
            text("name", Some(&value), 1, 200),
            Ok("Editor".into()),
            "trimmed"
        );
        assert_eq!(text("vendor", None, 0, 200), Ok(String::new()), "optional");
        assert!(text("name", None, 1, 200).is_err(), "required");
        assert!(text("name", Some(&json!(" ")), 1, 200).is_err(), "blank");
        assert!(
            text("name", Some(&json!("x".repeat(201))), 1, 200).is_err(),
            "too long"
        );
        assert!(text("name", Some(&json!("a\0b")), 1, 200).is_err(), "NUL");
        assert!(
            text("name", Some(&json!(3)), 1, 200).is_err(),
            "not a string"
        );
    }

    #[test]
    fn cents_are_integers_below_ten_to_the_twelve() {
        assert_eq!(cents("c", Some(&json!(0))), Ok(0), "zero");
        assert_eq!(
            cents("c", Some(&json!(999_999_999_999_i64))),
            Ok(999_999_999_999),
            "max"
        );
        for broken in [
            json!(-1),
            json!(1_000_000_000_000_i64),
            json!(1.5),
            json!("1"),
        ] {
            assert!(cents("c", Some(&broken)).is_err(), "{broken}");
        }
        assert!(cents("c", None).is_err(), "missing");
    }

    #[test]
    fn years_days_and_months_stay_from_2000_to_2100() {
        assert_eq!(year(Some(&json!(2100))), Ok(2100), "last year");
        assert!(year(Some(&json!(1999))).is_err(), "before");
        assert!(day("d", Some(&json!("2027-02-29"))).is_err(), "no such day");
        assert!(day("d", Some(&json!("2101-01-01"))).is_err(), "after");
        assert_eq!(
            day("d", Some(&json!("2028-02-29"))).map(show_day),
            Ok("2028-02-29".into()),
            "leap day"
        );
        assert_eq!(
            month("m", Some(&json!("2027-04"))).map(show_day),
            Ok("2027-04-01".into()),
            "first of the month"
        );
        for broken in ["2027-4", "2027-13", "2027-04-01", "1999-12"] {
            assert!(month("m", Some(&json!(broken))).is_err(), "{broken}");
        }
    }

    #[test]
    fn choices_integers_and_team_ids() {
        assert_eq!(
            choice("b", Some(&json!("yearly")), &["monthly", "yearly"]),
            Ok("yearly".into())
        );
        assert!(
            choice("b", Some(&json!("weekly")), &["monthly", "yearly"]).is_err(),
            "choice"
        );
        assert_eq!(integer("s", Some(&json!(1)), 1, 100_000), Ok(1), "from 1");
        assert!(
            integer("s", Some(&json!(100_001)), 1, 100_000).is_err(),
            "too many"
        );
        assert!(team_id(Some(&json!("nope"))).is_err(), "not a uuid");
    }

    #[test]
    fn list_queries_take_a_team_and_a_year() {
        let team = "00000000-0000-4000-8000-000000000000";
        assert!(team_year(Some(team), Some("2027")).is_ok(), "valid");
        for (team, year) in [
            (Some(team), Some("1999")),
            (Some(team), Some("+202")),
            (Some("nope"), Some("2027")),
            (None, Some("2027")),
            (Some(team), None),
        ] {
            assert!(team_year(team, year).is_err(), "{team:?} {year:?}");
        }
    }

    #[test]
    fn a_change_replaces_only_the_fields_it_gives_and_never_the_team() {
        let parse =
            |body: Value| bosco_contract::http::parse_fields(body.to_string().as_bytes()).unwrap();
        let known = ["teamId", "title", "state"];
        let current = json!({"teamId": "t", "title": "Old", "state": "open"});
        let merged = changed_fields(&parse(json!({"state": "filled"})), &known, &current).unwrap();
        assert_eq!(
            Value::Object(merged),
            json!({"teamId": "t", "title": "Old", "state": "filled"}),
            "merged"
        );
        assert!(
            check_change(&parse(json!({"state": "filled"})), &known).is_ok(),
            "valid"
        );
        assert!(
            check_change(&parse(json!({"teamId": "u"})), &known).is_err(),
            "team"
        );
        assert!(
            check_change(&parse(json!({"other": 1})), &known).is_err(),
            "unknown"
        );
        assert!(
            create_fields(&parse(json!({"other": 1})), &known).is_err(),
            "unknown on create"
        );
    }
}
