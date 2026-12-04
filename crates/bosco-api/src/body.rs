//! Request bodies and path ids as Nest reads them: Express's JSON parser (`application/json`
//! only, 100 kb; any other body is an empty object), class-validator's whitelist and field
//! messages (in its order: decorators run bottom-up, two failed `@Matches` share one message),
//! and `ParseUUIDPipe`.

use bosco_contract::http::hyphenated_uuid;
// The body parser is the contract's, shared with the module routes.
pub use bosco_contract::http::{JSON_BODY_LIMIT, JsonFields, collect, parse_fields};
use bosco_contract::validation::{Email, EmailRule, Name, NameRule};
use serde_json::Value;
use uuid::Uuid;

use crate::error::ApiError;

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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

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
