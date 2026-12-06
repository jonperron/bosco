//! What the dora routes share: the team checks (a team the manager does not own answers 404, as
//! a missing one), the write transaction held against erasure, the error bodies, and the period
//! and body rules.

use bosco_contract::axum::Json;
use bosco_contract::axum::http::StatusCode;
use bosco_contract::axum::http::header::RETRY_AFTER;
use bosco_contract::axum::response::{IntoResponse, Response};
use bosco_contract::http::{HttpError, hyphenated_uuid};
use bosco_contract::{CoreContract, ManagerHold, ModuleError};
use serde::de::DeserializeOwned;
use serde_json::json;
use sqlx::{PgPool, Postgres, Transaction};
use time::macros::format_description;
use time::{Date, Duration, OffsetDateTime, Time};
use utoipa::ToSchema;
use uuid::Uuid;

/// Days in the default period, and the most a period may span.
pub const DEFAULT_DAYS: i64 = 28;
pub const MAX_DAYS: i64 = 366;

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

pub fn invalid(message: impl Into<String>) -> Response {
    HttpError::InvalidBody(vec![message.into()]).into_response()
}

/// A JSON body into its DTO; any serde refusal (unknown field, wrong type, bad date) is a 400.
pub fn parse_body<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, Response> {
    serde_json::from_slice(bytes).map_err(|error| invalid(error.to_string()))
}

/// A control character (NUL included, which Postgres text refuses) or an invisible format
/// character (bidi overrides and isolates, zero-width marks) that could fake shown text.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}')
        || matches!(c, '\u{180e}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}')
        || matches!(c, '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

/// A text field of 1 to `max` characters, none of them [`hidden`].
pub fn text(name: &str, value: &str, max: usize) -> Result<(), Response> {
    let length = value.chars().count();
    if length == 0 || length > max || value.chars().any(hidden) {
        return Err(invalid(format!(
            "{name} must be 1 to {max} characters, without control or format characters"
        )));
    }
    Ok(())
}

/// A `team` query value, a hyphenated UUID.
pub fn team_param(team: Option<&str>) -> Result<Uuid, Response> {
    team.and_then(hyphenated_uuid)
        .ok_or_else(|| invalid("team must be a UUID"))
}

/// The ids of every team the manager owns.
pub async fn owned_team_ids(core: &CoreContract) -> Result<Vec<Uuid>, Response> {
    let teams = core.teams().await.map_err(IntoResponse::into_response)?;
    Ok(teams.into_iter().map(|team| team.id.0).collect())
}

/// `Ok` if the manager owns `team`; else 404 `team_not_found`, whether or not it exists.
pub async fn owned_team(core: &CoreContract, team: Uuid) -> Result<(), Response> {
    if owned_team_ids(core).await?.contains(&team) {
        Ok(())
    } else {
        Err(team_not_found())
    }
}

/// A period of whole UTC days, `from` and `to` included: `[start, end)` as instants.
pub struct Period {
    pub from: Date,
    pub to: Date,
    pub start: OffsetDateTime,
    pub end: OffsetDateTime,
}

impl Period {
    pub fn days(&self) -> i64 {
        (self.to - self.from).whole_days() + 1
    }
}

fn date(name: &str, raw: &str) -> Result<Date, Response> {
    Date::parse(raw, format_description!("[year]-[month]-[day]"))
        .map_err(|_| invalid(format!("{name} must be a date (YYYY-MM-DD)")))
}

/// `from` and `to` (YYYY-MM-DD, both included); either missing: the last [`DEFAULT_DAYS`] days
/// ending on `to`, or today. At most [`MAX_DAYS`] days.
pub fn period(from: Option<&str>, to: Option<&str>) -> Result<Period, Response> {
    let to = match to {
        Some(raw) => date("to", raw)?,
        None => OffsetDateTime::now_utc().date(),
    };
    let from = match from {
        Some(raw) => date("from", raw)?,
        None => to - Duration::days(DEFAULT_DAYS - 1),
    };
    if from > to {
        return Err(invalid("from must not be after to"));
    }
    let end = to.next_day().ok_or_else(|| invalid("to is out of range"))?;
    let period = Period {
        from,
        to,
        start: from.with_time(Time::MIDNIGHT).assume_utc(),
        end: end.with_time(Time::MIDNIGHT).assume_utc(),
    };
    if period.days() > MAX_DAYS {
        return Err(invalid(format!("the period spans at most {MAX_DAYS} days")));
    }
    Ok(period)
}

/// Seconds a write waits for the people lock, and tells a client to wait before it retries.
const PEOPLE_LOCK_SECONDS: u64 = 5;

/// A write transaction no erasure can outlive: it holds the core's people lock shared, so the
/// manager's erasure cannot commit while it runs and the `manager_id` it writes cannot land
/// after that erasure. 401 once the manager is erased, 503 while a people write holds the lock.
pub async fn begin_write(
    core: &CoreContract,
    db: &PgPool,
) -> Result<Transaction<'static, Postgres>, Response> {
    let mut tx = db.begin().await.map_err(database)?;
    bounded(&mut tx).await?;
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

/// Bounds a write transaction's lock wait and statements: a lock wait answers first.
pub async fn bounded(tx: &mut Transaction<'static, Postgres>) -> Result<(), Response> {
    for bound in [
        "set local lock_timeout = '5s'",
        "set local statement_timeout = '10s'",
    ] {
        sqlx::query(bound)
            .execute(&mut **tx)
            .await
            .map_err(database)?;
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_period_defaults_to_28_days_and_spans_at_most_366() {
        let default = period(None, Some("2026-12-06")).unwrap();
        assert_eq!(
            (default.from.to_string(), default.days()),
            ("2026-11-09".to_owned(), 28),
            "default period"
        );
        assert_eq!(
            period(Some("2025-01-01"), Some("2025-12-31"))
                .unwrap()
                .days(),
            365
        );
        assert_eq!(
            period(Some("2024-01-01"), Some("2024-12-31"))
                .unwrap()
                .days(),
            366
        );
        for (case, from, to) in [
            ("367 days", "2024-01-01", "2025-01-01"),
            ("reversed", "2026-02-02", "2026-02-01"),
            ("not a date", "2026-13-01", "2026-12-31"),
        ] {
            assert!(period(Some(from), Some(to)).is_err(), "{case}");
        }
    }
}
