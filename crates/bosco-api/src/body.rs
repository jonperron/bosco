//! Request bodies and path ids as Nest reads them: Express's JSON parser (`application/json`
//! only, 100 kb; any other body is an empty object), class-validator's whitelist and field
//! messages (in its order: decorators run bottom-up, two failed `@Matches` share one message),
//! and `ParseUUIDPipe`.

use std::collections::HashMap;
use std::fmt;

use axum::body::Bytes;
use axum::extract::{FromRequest, Request};
use axum::http::StatusCode;
use axum::http::header::CONTENT_TYPE;
use bosco_contract::validation::{Email, EmailRule, Name, NameRule};
use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::Value;
use uuid::Uuid;

use crate::error::ApiError;

/// body-parser's default `limit: '100kb'`; the routers apply it as their body limit.
pub const JSON_BODY_LIMIT: usize = 100 * 1024;

/// A JSON body's top-level fields, in the order sent. A repeated key keeps its first place and
/// its last value, as `JSON.parse` does; an array's fields are its indexes.
#[derive(Debug, Default)]
pub struct JsonFields(Vec<(String, Value)>);

impl JsonFields {
    pub fn get(&self, field: &str) -> Option<&Value> {
        self.0
            .iter()
            .find(|(key, _)| key == field)
            .map(|(_, value)| value)
    }

    /// `forbidNonWhitelisted`: one message per field the DTO does not declare.
    pub fn unknown(&self, known: &[&str]) -> Vec<String> {
        self.0
            .iter()
            .filter(|(key, _)| !known.contains(&key.as_str()))
            .map(|(key, _)| format!("property {key} should not exist"))
            .collect()
    }
}

impl<S: Send + Sync> FromRequest<S> for JsonFields {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, ApiError> {
        let is_json = request
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(is_json_media_type);
        if !is_json {
            return Ok(Self::default());
        }
        let bytes =
            Bytes::from_request(request, state)
                .await
                .map_err(|rejection| match rejection.status() {
                    StatusCode::PAYLOAD_TOO_LARGE => ApiError::PayloadTooLarge,
                    _ => ApiError::MalformedJson,
                })?;
        parse_fields(&bytes)
    }
}

/// type-is `application/json`: the media type, any parameters, any case.
fn is_json_media_type(value: &str) -> bool {
    value
        .split(';')
        .next()
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
}

/// body-parser's strict mode: an empty body is `{}`, a top level other than an object or an
/// array is refused.
pub(crate) fn parse_fields(bytes: &[u8]) -> Result<JsonFields, ApiError> {
    match bytes.iter().find(|byte| !byte.is_ascii_whitespace()) {
        None => Ok(JsonFields::default()),
        Some(b'{' | b'[') => serde_json::from_slice(bytes).map_err(|_| ApiError::MalformedJson),
        Some(_) => Err(ApiError::MalformedJson),
    }
}

impl<'de> Deserialize<'de> for JsonFields {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(FieldsVisitor)
    }
}

struct FieldsVisitor;

impl<'de> Visitor<'de> for FieldsVisitor {
    type Value = JsonFields;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a JSON object or array")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<JsonFields, A::Error> {
        let mut fields = Vec::new();
        // Linear in the body size: a 100 kb body can hold tens of thousands of keys.
        let mut positions = HashMap::new();
        while let Some((key, value)) = map.next_entry::<String, Value>()? {
            match positions.get(&key).and_then(|&index| fields.get_mut(index)) {
                Some((_, slot)) => *slot = value,
                None => {
                    positions.insert(key.clone(), fields.len());
                    fields.push((key, value));
                }
            }
        }
        Ok(JsonFields(fields))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<JsonFields, A::Error> {
        let mut fields = Vec::new();
        while let Some(value) = seq.next_element::<Value>()? {
            fields.push((fields.len().to_string(), value));
        }
        Ok(JsonFields(fields))
    }
}

/// Keeps the value of a valid field; appends a broken field's messages.
pub fn collect<T>(messages: &mut Vec<String>, field: Result<T, Vec<String>>) -> Option<T> {
    match field {
        Ok(value) => Some(value),
        Err(broken) => {
            messages.extend(broken);
            None
        }
    }
}

/// A display or team name: `@IsString @IsNotEmpty @MaxLength(200) @Matches @Matches`.
pub fn name_field(field: &str, value: Option<&Value>) -> Result<Name, Vec<String>> {
    let control = format!("{field} must not contain control or format characters");
    let too_long = format!("{field} must be shorter than or equal to 200 characters");
    let empty = format!("{field} should not be empty");
    match value {
        Some(Value::String(raw)) => Name::parse(raw).map_err(|rules| {
            let mut messages = Vec::new();
            if rules.contains(&NameRule::ControlCharacter) {
                messages.push(control);
            } else if rules.contains(&NameRule::NoLetterOrNumber) {
                messages.push(format!("{field} must contain a letter or a number"));
            }
            if rules.contains(&NameRule::TooLong) {
                messages.push(too_long);
            }
            if rules.contains(&NameRule::Empty) {
                messages.push(empty);
            }
            messages
        }),
        other => {
            let mut messages = vec![control, too_long];
            if matches!(other, None | Some(Value::Null)) {
                messages.push(empty);
            }
            messages.push(format!("{field} must be a string"));
            Err(messages)
        }
    }
}

/// An email: `@IsEmail @Matches(ASCII) @MaxLength(320)`.
pub fn email_field(field: &str, value: Option<&Value>) -> Result<Email, Vec<String>> {
    let too_long = format!("{field} must be shorter than or equal to 320 characters");
    let ascii = format!("{field} must be ASCII");
    let not_email = format!("{field} must be an email");
    match value {
        Some(Value::String(raw)) => Email::parse(raw).map_err(|rules| {
            [
                (EmailRule::TooLong, too_long),
                (EmailRule::NotAscii, ascii),
                (EmailRule::NotEmail, not_email),
            ]
            .into_iter()
            .filter(|(rule, _)| rules.contains(rule))
            .map(|(_, message)| message)
            .collect()
        }),
        _ => Err(vec![too_long, ascii, not_email]),
    }
}

/// `@IsUUID()` (validator.js, any version): the nil and max uuids, or version 1 to 8 with the
/// RFC variant.
pub fn uuid_field(field: &str, value: Option<&Value>) -> Result<Uuid, Vec<String>> {
    let strict = value
        .and_then(Value::as_str)
        .filter(|raw| {
            let bytes = raw.as_bytes();
            let versioned = matches!(bytes.get(14), Some(b'1'..=b'8'))
                && matches!(bytes.get(19), Some(b'8' | b'9' | b'a' | b'b' | b'A' | b'B'));
            versioned
                || raw.eq_ignore_ascii_case("00000000-0000-0000-0000-000000000000")
                || raw.eq_ignore_ascii_case("ffffffff-ffff-ffff-ffff-ffffffffffff")
        })
        .and_then(hyphenated_uuid);
    strict.ok_or_else(|| vec![format!("{field} must be a UUID")])
}

/// `ParseUUIDPipe`: any hyphenated hex uuid, else 400.
pub fn path_uuid(raw: &str) -> Result<Uuid, ApiError> {
    hyphenated_uuid(raw).ok_or(ApiError::InvalidId)
}

/// 8-4-4-4-12 hex digits only: `Uuid::parse_str` also takes braces, urns and the simple form.
fn hyphenated_uuid(raw: &str) -> Option<Uuid> {
    let shaped = raw.len() == 36
        && raw.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        });
    shaped.then(|| Uuid::parse_str(raw).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn fields(body: &str) -> JsonFields {
        parse_fields(body.as_bytes()).unwrap()
    }

    #[test]
    fn keeps_the_order_sent_and_the_last_value_of_a_repeated_key() {
        let parsed = fields(r#"{"zz": 1, "displayName": null, "aa": 2, "zz": 3}"#);
        assert_eq!(
            parsed.unknown(&["displayName", "email"]),
            [
                "property zz should not exist",
                "property aa should not exist"
            ]
        );
        assert_eq!(parsed.get("zz"), Some(&json!(3)));
        assert_eq!(
            fields("[1]").unknown(&["personId"]),
            ["property 0 should not exist"]
        );
        assert!(fields("  ").0.is_empty(), "an empty body is {{}}");
    }

    #[test]
    fn refuses_what_strict_body_parser_refuses() {
        for body in [r#""str""#, "null", "5", "{", r#"{"a":}"#] {
            assert_eq!(
                parse_fields(body.as_bytes()).err(),
                Some(ApiError::MalformedJson),
                "{body}"
            );
        }
    }

    #[test]
    fn reads_only_json_media_types() {
        assert!(is_json_media_type("application/json"));
        assert!(is_json_media_type("Application/JSON; charset=utf-8"));
        assert!(!is_json_media_type("text/plain"));
        assert!(!is_json_media_type("application/merge-patch+json"));
    }

    // The expected lists are Nest's answers (ValidationPipe on CreatePersonBody, TeamNameBody).
    #[test]
    fn name_messages_follow_class_validator() {
        let null = name_field("displayName", Some(&Value::Null)).unwrap_err();
        assert_eq!(
            null,
            [
                "displayName must not contain control or format characters",
                "displayName must be shorter than or equal to 200 characters",
                "displayName should not be empty",
                "displayName must be a string",
            ]
        );
        let number = name_field("displayName", Some(&json!(5))).unwrap_err();
        assert_eq!(number.len(), 3, "a number is not empty: {number:?}");
        let blank = name_field("displayName", Some(&json!(" "))).unwrap_err();
        assert_eq!(
            blank,
            [
                "displayName must contain a letter or a number",
                "displayName should not be empty",
            ]
        );
        let bell = name_field("name", Some(&json!("\u{7}"))).unwrap_err();
        assert_eq!(bell, ["name must not contain control or format characters"]);
        assert_eq!(
            name_field("name", Some(&json!("  Platform ")))
                .unwrap()
                .as_str(),
            "Platform"
        );
    }

    #[test]
    fn email_messages_follow_class_validator() {
        assert_eq!(
            email_field("email", None).unwrap_err(),
            [
                "email must be shorter than or equal to 320 characters",
                "email must be ASCII",
                "email must be an email",
            ]
        );
        assert_eq!(
            email_field("email", Some(&json!("x"))).unwrap_err(),
            ["email must be an email"]
        );
        assert!(email_field("email", Some(&json!(" a@example.test "))).is_ok());
    }

    #[test]
    fn uuids_follow_validator_and_parse_uuid_pipe() {
        let any_hex = "12345678-1234-1234-1234-123456789abc";
        assert!(path_uuid(any_hex).is_ok(), "the pipe takes any hex uuid");
        assert!(
            uuid_field("personId", Some(&json!(any_hex))).is_err(),
            "IsUUID wants a version and the RFC variant"
        );
        let v4 = "12345678-1234-4234-8234-123456789ABC";
        assert!(uuid_field("personId", Some(&json!(v4))).is_ok());
        let nil = "00000000-0000-0000-0000-000000000000";
        assert!(uuid_field("personId", Some(&json!(nil))).is_ok());
        for refused in [
            "{12345678-1234-4234-8234-123456789abc}",
            "nope",
            "123456781234423482341234567890ab",
        ] {
            assert_eq!(path_uuid(refused), Err(ApiError::InvalidId), "{refused}");
        }
        assert_eq!(
            uuid_field("personId", Some(&json!(7))).unwrap_err(),
            ["personId must be a UUID"]
        );
    }
}
