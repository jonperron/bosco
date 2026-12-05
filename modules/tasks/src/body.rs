//! Request bodies and queries, validated field by field: every broken field adds its message,
//! unknown fields are refused, and a body never maps straight to a row.

use bosco_contract::http::{HttpError, JsonFields, collect, hyphenated_uuid};
use serde_json::Value;
use time::{Date, Month};
use uuid::Uuid;

pub const TITLE_MAX_LENGTH: usize = 200;
pub const NOTES_MAX_LENGTH: usize = 4000;
/// Time slots and durations move in steps of this many minutes.
pub const STEP_MINUTES: i32 = 15;
pub const DURATION_MAX_MINUTES: i32 = 24 * 60;

const FIELDS: [&str; 7] = [
    "title",
    "notes",
    "personId",
    "dueDate",
    "startTime",
    "durationMinutes",
    "done",
];

/// The scheduling of a task: a time needs a date, a duration needs a time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Schedule {
    /// `YYYY-MM-DD`.
    pub due_date: Option<String>,
    /// `HH:MM`, on a 15-minute step.
    pub start_time: Option<String>,
    pub duration_minutes: Option<i32>,
}

impl Schedule {
    pub fn check(&self) -> Result<(), HttpError> {
        let mut messages = Vec::new();
        if self.start_time.is_some() && self.due_date.is_none() {
            messages.push("startTime needs a dueDate".to_owned());
        }
        if self.duration_minutes.is_some() && self.start_time.is_none() {
            messages.push("durationMinutes needs a startTime".to_owned());
        }
        if messages.is_empty() {
            Ok(())
        } else {
            Err(HttpError::InvalidBody(messages))
        }
    }
}

/// A create or a change: `None` leaves a field as it is (a create starts from empty);
/// `Some(None)` clears a nullable one.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TaskChanges {
    pub title: Option<String>,
    pub notes: Option<String>,
    pub person_id: Option<Option<Uuid>>,
    pub due_date: Option<Option<String>>,
    pub start_time: Option<Option<String>>,
    pub duration_minutes: Option<Option<i32>>,
    pub done: Option<bool>,
}

impl TaskChanges {
    /// A create needs a title; a change may give any subset of the fields.
    pub fn parse(fields: &JsonFields, create: bool) -> Result<Self, HttpError> {
        let mut messages = fields.unknown(&FIELDS);
        let mut changes = Self::default();
        match fields.get("title") {
            None if create => messages.push("title must be a string".to_owned()),
            None => {}
            Some(value) => changes.title = collect(&mut messages, title(value)),
        }
        if let Some(value) = fields.get("notes") {
            changes.notes = collect(&mut messages, notes(value));
        }
        if let Some(value) = fields.get("personId") {
            changes.person_id = collect(&mut messages, nullable(value, person_id));
        }
        if let Some(value) = fields.get("dueDate") {
            changes.due_date = collect(&mut messages, nullable(value, due_date));
        }
        if let Some(value) = fields.get("startTime") {
            changes.start_time = collect(&mut messages, nullable(value, start_time));
        }
        if let Some(value) = fields.get("durationMinutes") {
            changes.duration_minutes = collect(&mut messages, nullable(value, duration));
        }
        if let Some(value) = fields.get("done") {
            changes.done = collect(&mut messages, done(value));
        }
        if messages.is_empty() {
            Ok(changes)
        } else {
            Err(HttpError::InvalidBody(messages))
        }
    }

    /// The schedule once these changes apply to `current`.
    pub fn schedule(&self, current: &Schedule) -> Schedule {
        Schedule {
            due_date: self.due_date.clone().unwrap_or(current.due_date.clone()),
            start_time: self
                .start_time
                .clone()
                .unwrap_or(current.start_time.clone()),
            duration_minutes: self.duration_minutes.unwrap_or(current.duration_minutes),
        }
    }
}

fn nullable<T>(
    value: &Value,
    parse: fn(&Value) -> Result<T, Vec<String>>,
) -> Result<Option<T>, Vec<String>> {
    match value {
        Value::Null => Ok(None),
        other => parse(other).map(Some),
    }
}

fn title(value: &Value) -> Result<String, Vec<String>> {
    match value {
        // Postgres text holds no NUL.
        Value::String(text) if text.contains('\0') => {
            Err(vec!["title must not contain NUL characters".to_owned()])
        }
        Value::String(text) if text.trim().is_empty() => {
            Err(vec!["title should not be empty".to_owned()])
        }
        Value::String(text) if text.chars().count() > TITLE_MAX_LENGTH => Err(vec![format!(
            "title must be shorter than or equal to {TITLE_MAX_LENGTH} characters"
        )]),
        Value::String(text) => Ok(text.trim().to_owned()),
        _ => Err(vec!["title must be a string".to_owned()]),
    }
}

fn notes(value: &Value) -> Result<String, Vec<String>> {
    match value {
        Value::String(text) if text.contains('\0') => {
            Err(vec!["notes must not contain NUL characters".to_owned()])
        }
        Value::String(text) if text.chars().count() > NOTES_MAX_LENGTH => Err(vec![format!(
            "notes must be shorter than or equal to {NOTES_MAX_LENGTH} characters"
        )]),
        Value::String(text) => Ok(text.clone()),
        _ => Err(vec!["notes must be a string".to_owned()]),
    }
}

fn person_id(value: &Value) -> Result<Uuid, Vec<String>> {
    value
        .as_str()
        .and_then(hyphenated_uuid)
        .ok_or_else(|| vec!["personId must be a UUID".to_owned()])
}

fn done(value: &Value) -> Result<bool, Vec<String>> {
    value
        .as_bool()
        .ok_or_else(|| vec!["done must be a boolean value".to_owned()])
}

fn due_date(value: &Value) -> Result<String, Vec<String>> {
    value
        .as_str()
        .filter(|text| parse_date(text).is_some())
        .map(str::to_owned)
        .ok_or_else(|| vec!["dueDate must be a date, YYYY-MM-DD".to_owned()])
}

fn start_time(value: &Value) -> Result<String, Vec<String>> {
    let valid = |text: &str| {
        let (hours, minutes) = text.split_once(':')?;
        let both_digits = |part: &str| part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit());
        let (hours, minutes): (i32, i32) = match both_digits(hours) && both_digits(minutes) {
            true => (hours.parse().ok()?, minutes.parse().ok()?),
            false => return None,
        };
        (hours < 24 && minutes < 60 && minutes % STEP_MINUTES == 0).then_some(())
    };
    value
        .as_str()
        .filter(|text| valid(text).is_some())
        .map(str::to_owned)
        .ok_or_else(|| vec!["startTime must be a time, HH:MM on a 15-minute step".to_owned()])
}

fn duration(value: &Value) -> Result<i32, Vec<String>> {
    value
        .as_i64()
        .and_then(|minutes| i32::try_from(minutes).ok())
        .filter(|minutes| {
            (STEP_MINUTES..=DURATION_MAX_MINUTES).contains(minutes) && minutes % STEP_MINUTES == 0
        })
        .ok_or_else(|| {
            vec![format!(
                "durationMinutes must be a multiple of {STEP_MINUTES} from {STEP_MINUTES} to \
                 {DURATION_MAX_MINUTES}"
            )]
        })
}

/// A `YYYY-MM-DD` calendar date, nothing else.
pub fn parse_date(text: &str) -> Option<Date> {
    let bytes = text.as_bytes();
    let shaped = bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    if !shaped {
        return None;
    }
    // Postgres has no year 0.
    let year = text
        .get(0..4)?
        .parse()
        .ok()
        .filter(|year: &i32| *year >= 1)?;
    let month = Month::try_from(text.get(5..7)?.parse::<u8>().ok()?).ok()?;
    let day = text.get(8..10)?.parse().ok()?;
    Date::from_calendar_date(year, month, day).ok()
}

/// What `GET tasks` lists: a dated range, both days included, or the undated tasks.
#[derive(Debug, PartialEq, Eq)]
pub enum TaskQuery {
    Range { from: String, to: String },
    Undated,
}

impl TaskQuery {
    pub fn parse(
        from: Option<&str>,
        to: Option<&str>,
        undated: Option<&str>,
    ) -> Result<Self, HttpError> {
        let invalid = |message: &str| HttpError::InvalidBody(vec![message.to_owned()]);
        match (from, to, undated) {
            (None, None, Some("true")) => Ok(Self::Undated),
            (Some(from), Some(to), None) => match (parse_date(from), parse_date(to)) {
                (Some(start), Some(end)) if start <= end => Ok(Self::Range {
                    from: from.to_owned(),
                    to: to.to_owned(),
                }),
                (Some(_), Some(_)) => Err(invalid("from must not be after to")),
                _ => Err(invalid("from and to must be dates, YYYY-MM-DD")),
            },
            _ => Err(invalid("give from and to, or undated=true")),
        }
    }
}

#[cfg(test)]
mod tests {
    use bosco_contract::http::parse_fields;
    use serde_json::json;

    use super::*;

    fn parse(body: Value, create: bool) -> Result<TaskChanges, HttpError> {
        TaskChanges::parse(&parse_fields(body.to_string().as_bytes())?, create)
    }

    fn invalid(list: &[&str]) -> HttpError {
        HttpError::InvalidBody(list.iter().map(|&message| message.to_owned()).collect())
    }

    #[test]
    fn a_create_needs_a_title_and_valid_fields() {
        let full = parse(
            json!({"title": " Prepare review ", "notes": "n", "dueDate": "2026-02-28",
                "startTime": "09:45", "durationMinutes": 30, "personId": null}),
            true,
        )
        .unwrap();
        assert_eq!(
            full.title.as_deref(),
            Some("Prepare review"),
            "trimmed title"
        );
        assert_eq!(full.person_id, Some(None), "null clears");
        let cases = [
            (json!({}), invalid(&["title must be a string"])),
            (
                json!({"title": "  "}),
                invalid(&["title should not be empty"]),
            ),
            (
                json!({"title": "x".repeat(201)}),
                invalid(&["title must be shorter than or equal to 200 characters"]),
            ),
            (
                json!({"title": "t", "notes": "x".repeat(4001)}),
                invalid(&["notes must be shorter than or equal to 4000 characters"]),
            ),
            (
                json!({"title": "t\0"}),
                invalid(&["title must not contain NUL characters"]),
            ),
            (
                json!({"title": "t", "notes": "\0"}),
                invalid(&["notes must not contain NUL characters"]),
            ),
            (
                json!({"title": "t", "dueDate": "0000-01-01"}),
                invalid(&["dueDate must be a date, YYYY-MM-DD"]),
            ),
            (
                json!({"title": "t", "dueDate": "2026-02-30"}),
                invalid(&["dueDate must be a date, YYYY-MM-DD"]),
            ),
            (
                json!({"title": "t", "startTime": "09:10"}),
                invalid(&["startTime must be a time, HH:MM on a 15-minute step"]),
            ),
            (
                json!({"title": "t", "startTime": "24:00"}),
                invalid(&["startTime must be a time, HH:MM on a 15-minute step"]),
            ),
            (
                json!({"title": "t", "durationMinutes": 20}),
                invalid(&["durationMinutes must be a multiple of 15 from 15 to 1440"]),
            ),
            (
                json!({"title": "t", "personId": "kim"}),
                invalid(&["personId must be a UUID"]),
            ),
            (
                json!({"title": "t", "authorManagerId": "x"}),
                invalid(&["property authorManagerId should not exist"]),
            ),
        ];
        for (body, expected) in cases {
            let case = body.to_string();
            assert_eq!(
                parse(body, true),
                Err(expected),
                "{}",
                &case[..case.len().min(60)]
            );
        }
    }

    #[test]
    fn a_change_may_give_any_subset() {
        assert_eq!(
            parse(json!({}), false),
            Ok(TaskChanges::default()),
            "empty change"
        );
        let done = parse(json!({"done": true}), false).unwrap();
        assert_eq!(done.done, Some(true), "done");
        assert_eq!(
            parse(json!({"done": "yes"}), false),
            Err(invalid(&["done must be a boolean value"])),
            "done type"
        );
    }

    #[test]
    fn a_time_needs_a_date_and_a_duration_needs_a_time() {
        let dated = Schedule {
            due_date: Some("2026-03-02".into()),
            start_time: Some("10:00".into()),
            duration_minutes: Some(60),
        };
        assert_eq!(dated.check(), Ok(()), "complete");
        let clear_date = TaskChanges {
            due_date: Some(None),
            ..TaskChanges::default()
        };
        assert_eq!(
            clear_date.schedule(&dated).check(),
            Err(invalid(&["startTime needs a dueDate"])),
            "clearing the date alone"
        );
        let clear_all = TaskChanges {
            due_date: Some(None),
            start_time: Some(None),
            duration_minutes: Some(None),
            ..TaskChanges::default()
        };
        assert_eq!(clear_all.schedule(&dated), Schedule::default(), "cleared");
        let lone_duration = Schedule {
            duration_minutes: Some(15),
            ..Schedule::default()
        };
        assert_eq!(
            lone_duration.check(),
            Err(invalid(&["durationMinutes needs a startTime"])),
            "duration alone"
        );
    }

    #[test]
    fn queries_take_a_range_or_undated() {
        assert_eq!(
            TaskQuery::parse(Some("2026-03-02"), Some("2026-03-08"), None),
            Ok(TaskQuery::Range {
                from: "2026-03-02".into(),
                to: "2026-03-08".into()
            }),
            "range"
        );
        assert_eq!(
            TaskQuery::parse(None, None, Some("true")),
            Ok(TaskQuery::Undated),
            "undated"
        );
        for (from, to, undated) in [
            (Some("2026-03-09"), Some("2026-03-08"), None),
            (Some("2026-3-2"), Some("2026-03-08"), None),
            (Some("2026-03-02"), None, None),
            (None, None, None),
            (Some("2026-03-02"), Some("2026-03-08"), Some("true")),
        ] {
            assert!(
                TaskQuery::parse(from, to, undated).is_err(),
                "{from:?} {to:?} {undated:?}"
            );
        }
    }
}
