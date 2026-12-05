//! The rules of a survey: what a manager writes (title, language, questions, closing day,
//! recipients) and what a person answers. Every check returns its messages, the 400 body.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::{Date, Month};
use utoipa::ToSchema;
use uuid::Uuid;

pub const MAX_TITLE: usize = 200;
pub const MAX_QUESTIONS: usize = 20;
pub const MAX_PROMPT: usize = 500;
pub const MIN_OPTIONS: usize = 2;
pub const MAX_OPTIONS: usize = 6;
pub const MAX_OPTION: usize = 200;
pub const MAX_TEXT_ANSWER: usize = 2000;
/// A sanity bound on the raw `personIds` list (a 400 above); repeats count.
pub const MAX_PERSON_IDS: usize = 500;
/// At most this many people per survey, a 422 above.
// shortcut: one survey's mails must fit the core's 100 mails per manager per hour, as a
// rate-limited job fails for good; raise it once the job runner retries rate-limited jobs
// after their wait (the planned job-runner retry PR).
pub const MAX_RECIPIENTS: usize = 100;
/// A survey opens only with this many recipients: fewer would name everyone.
pub const MIN_RECIPIENTS: usize = 3;

/// The language of the mail and of the answer page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Fr,
    En,
}

impl Language {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fr => "fr",
            Self::En => "en",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "fr" => Some(Self::Fr),
            "en" => Some(Self::En),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum QuestionKind {
    /// 1 to 5.
    Scale,
    /// One of 2 to 6 options.
    Choice,
    /// Free text, up to 2000 characters.
    Text,
}

/// One question; `options` only for a choice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Question {
    pub kind: QuestionKind,
    #[schema(min_length = 1, max_length = 500)]
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schema(max_items = 6)]
    pub options: Vec<String>,
}

/// A create or replace body: the whole draft.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SurveyBody {
    #[schema(min_length = 1, max_length = 200)]
    pub title: String,
    pub language: Language,
    #[schema(min_items = 1, max_items = 20)]
    pub questions: Vec<Question>,
    /// Last day answers are taken, `YYYY-MM-DD`, included.
    #[serde(default)]
    #[schema(format = Date)]
    pub closes_on: Option<String>,
    /// People you manage now; picked one by one or by team.
    #[schema(max_items = 500, value_type = Vec<String>)]
    pub person_ids: Vec<Uuid>,
}

fn blank_or_controls(text: &str) -> bool {
    text.trim().is_empty() || text.chars().any(char::is_control)
}

impl SurveyBody {
    /// The body's messages, empty when it keeps every rule. Person ids are checked against the
    /// core by the route.
    pub fn check(&self) -> Vec<String> {
        let mut messages = Vec::new();
        // The title goes into a mail subject: one line.
        if blank_or_controls(&self.title) || self.title.chars().count() > MAX_TITLE {
            messages.push(format!(
                "title must be 1 to {MAX_TITLE} characters on one line"
            ));
        }
        if self.questions.is_empty() || self.questions.len() > MAX_QUESTIONS {
            messages.push(format!(
                "questions must hold 1 to {MAX_QUESTIONS} questions"
            ));
        }
        for (index, question) in self.questions.iter().enumerate() {
            messages.extend(check_question(index, question));
        }
        if self
            .closes_on
            .as_deref()
            .is_some_and(|day| parse_date(day).is_none())
        {
            messages.push("closesOn must be a date, YYYY-MM-DD".to_owned());
        }
        if self.person_ids.len() > MAX_PERSON_IDS {
            messages.push(format!("personIds must hold at most {MAX_PERSON_IDS} ids"));
        }
        messages
    }

    /// The person ids, each once, in the order given.
    pub fn recipients(&self) -> Vec<Uuid> {
        let mut seen = Vec::with_capacity(self.person_ids.len());
        for id in &self.person_ids {
            if !seen.contains(id) {
                seen.push(*id);
            }
        }
        seen
    }
}

fn check_question(index: usize, question: &Question) -> Vec<String> {
    let mut messages = Vec::new();
    // NUL: PostgreSQL's jsonb refuses it.
    if question.prompt.trim().is_empty()
        || question.prompt.contains('\0')
        || question.prompt.chars().count() > MAX_PROMPT
    {
        messages.push(format!(
            "questions.{index}.prompt must be 1 to {MAX_PROMPT} characters"
        ));
    }
    match question.kind {
        QuestionKind::Choice => {
            let count = question.options.len();
            let bad_option = question.options.iter().any(|option| {
                option.trim().is_empty()
                    || option.contains('\0')
                    || option.chars().count() > MAX_OPTION
            });
            if !(MIN_OPTIONS..=MAX_OPTIONS).contains(&count) || bad_option {
                messages.push(format!(
                    "questions.{index}.options must hold {MIN_OPTIONS} to {MAX_OPTIONS} options \
                     of 1 to {MAX_OPTION} characters"
                ));
            }
        }
        QuestionKind::Scale | QuestionKind::Text if !question.options.is_empty() => {
            messages.push(format!("questions.{index}.options is only for a choice"));
        }
        QuestionKind::Scale | QuestionKind::Text => {}
    }
    messages
}

/// `YYYY-MM-DD`, a real day from year 1.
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
    let year: i32 = text.get(0..4)?.parse().ok().filter(|year| *year >= 1)?;
    let month: u8 = text.get(5..7)?.parse().ok()?;
    let day: u8 = text.get(8..10)?.parse().ok()?;
    Date::from_calendar_date(year, Month::try_from(month).ok()?, day).ok()
}

/// One stored answer per question, in order: a scale value, a choice index, a text, or null
/// for a question left out (a blank text too: it must not count towards the 3-answer
/// threshold). `Err` holds the 400 messages.
pub fn check_answers(questions: &[Question], answers: &Value) -> Result<Value, Vec<String>> {
    let Some(given) = answers.as_array() else {
        return Err(vec!["answers must be an array".to_owned()]);
    };
    if given.len() != questions.len() {
        return Err(vec![format!(
            "answers must hold one entry per question ({})",
            questions.len()
        )]);
    }
    let mut messages = Vec::new();
    for (index, (question, answer)) in questions.iter().zip(given).enumerate() {
        let valid = match (question.kind, answer) {
            (_, Value::Null) => true,
            (QuestionKind::Scale, value) => value.as_u64().is_some_and(|v| (1..=5).contains(&v)),
            (QuestionKind::Choice, value) => value
                .as_u64()
                .is_some_and(|v| usize::try_from(v).is_ok_and(|v| v < question.options.len())),
            (QuestionKind::Text, Value::String(text)) => {
                !text.contains('\0') && text.chars().count() <= MAX_TEXT_ANSWER
            }
            (QuestionKind::Text, _) => false,
        };
        if !valid {
            messages.push(format!("answers.{index} does not fit its question"));
        }
    }
    if messages.is_empty() {
        let stored = given
            .iter()
            .map(|answer| match answer {
                Value::String(text) if text.trim().is_empty() => Value::Null,
                other => other.clone(),
            })
            .collect();
        Ok(Value::Array(stored))
    } else {
        Err(messages)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn questions() -> Vec<Question> {
        serde_json::from_value(json!([
            {"kind": "scale", "prompt": "How is the pace?"},
            {"kind": "choice", "prompt": "Best day?", "options": ["Monday", "Friday"]},
            {"kind": "text", "prompt": "Anything else?"},
        ]))
        .unwrap()
    }

    fn body(value: Value) -> SurveyBody {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_valid_body_has_no_message_and_a_broken_one_names_each_rule() {
        let valid = body(json!({
            "title": "Q4 team health", "language": "en", "questions": questions(),
            "closesOn": "2026-12-31", "personIds": [],
        }));
        assert!(valid.check().is_empty(), "valid body: {:?}", valid.check());
        let broken = body(json!({
            "title": "two\nlines", "language": "fr",
            "questions": [
                {"kind": "choice", "prompt": " ", "options": ["only one"]},
                {"kind": "scale", "prompt": "ok", "options": ["no"]},
            ],
            "closesOn": "2026-02-30", "personIds": [],
        }));
        assert_eq!(broken.check().len(), 5, "messages: {:?}", broken.check());
    }

    #[test]
    fn unknown_fields_and_languages_are_refused() {
        let extra = json!({"title": "t", "language": "en", "questions": [], "personIds": [],
            "state": "open"});
        assert!(
            serde_json::from_value::<SurveyBody>(extra).is_err(),
            "unknown field"
        );
        let german = json!({"title": "t", "language": "de", "questions": [], "personIds": []});
        assert!(
            serde_json::from_value::<SurveyBody>(german).is_err(),
            "language"
        );
    }

    #[test]
    fn answers_fit_their_questions_or_are_refused() {
        let questions = questions();
        assert!(
            check_answers(&questions, &json!([5, 1, "fine"])).is_ok(),
            "all answered"
        );
        assert!(
            check_answers(&questions, &json!([null, null, null])).is_ok(),
            "all left out"
        );
        assert!(
            check_answers(&questions, &json!([3, 1])).is_err(),
            "too short"
        );
        assert!(
            check_answers(&questions, &json!({"a": 1})).is_err(),
            "not an array"
        );
        let broken = check_answers(&questions, &json!([6, 2, 3])).unwrap_err();
        assert_eq!(broken.len(), 3, "each broken answer: {broken:?}");
        let long = "x".repeat(MAX_TEXT_ANSWER + 1);
        assert!(
            check_answers(&questions, &json!([1, 0, long])).is_err(),
            "text too long"
        );
    }

    #[test]
    fn nul_is_refused_and_a_blank_text_is_stored_as_left_out() {
        let nul = body(json!({
            "title": "t", "language": "en", "personIds": [],
            "questions": [
                {"kind": "text", "prompt": "a\u{0}b"},
                {"kind": "choice", "prompt": "ok", "options": ["x\u{0}", "y"]},
            ],
        }));
        assert_eq!(nul.check().len(), 2, "prompt and option: {:?}", nul.check());
        assert!(
            check_answers(&questions(), &json!([1, 0, "a\u{0}"])).is_err(),
            "NUL in a text"
        );
        assert_eq!(
            check_answers(&questions(), &json!([1, 0, " \n "])),
            Ok(json!([1, 0, null])),
            "blank text"
        );
    }

    #[test]
    fn recipients_drop_repeats() {
        let id = Uuid::new_v4();
        let other = Uuid::new_v4();
        let body = body(json!({"title": "t", "language": "en", "questions": [],
            "personIds": [id, other, id]}));
        assert_eq!(body.recipients(), vec![id, other], "each person once");
    }
}
