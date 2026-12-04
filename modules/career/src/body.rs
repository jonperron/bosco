//! Request field rules as class-validator answers them: its messages, and per property the
//! decorators' order, bottom-up (each list below is in that order). `null` is validated where
//! Nest's DTOs use `ValidateIf(isPresent)`; a missing field is skipped there.

use bosco_contract::http::hyphenated_uuid;
use serde_json::Value;
use time::format_description::well_known::Iso8601;
use time::macros::format_description;
use time::{Date, OffsetDateTime, PrimitiveDateTime};

/// A field's value, or its messages.
pub type Field<T> = Result<T, Vec<String>>;

/// `String.prototype.trim`: JavaScript's white space and line terminators. Not `str::trim`,
/// which also strips U+0085 and keeps U+FEFF.
pub fn js_trim(text: &str) -> &str {
    text.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}')
}

/// `@IsString() [@IsNotEmpty()] @MaxLength(max)`, after `@Transform(trim)` when `trim`. Length in
/// UTF-16 code units, as JavaScript counts.
pub fn text(
    name: &str,
    value: Option<&Value>,
    max: usize,
    not_empty: bool,
    trim: bool,
) -> Field<String> {
    let too_long = format!("{name} must be shorter than or equal to {max} characters");
    let empty = format!("{name} should not be empty");
    match value {
        Some(Value::String(raw)) => {
            let text = if trim { js_trim(raw) } else { raw.as_str() };
            if text.encode_utf16().count() > max {
                Err(vec![too_long])
            } else if not_empty && text.is_empty() {
                Err(vec![empty])
            } else {
                Ok(text.to_owned())
            }
        }
        other => {
            let mut messages = vec![too_long];
            if not_empty && matches!(other, None | Some(Value::Null)) {
                messages.push(empty);
            }
            messages.push(format!("{name} must be a string"));
            Err(messages)
        }
    }
}

/// `@IsISO8601({ strict: true })`, then `new Date(value)`: the instant, to the millisecond.
/// shortcut: accepts the ISO 8601 forms `time` parses (a subset of validator.js's, which also
/// takes forms `new Date` cannot read: Nest answers 500 for those); a date-time without an
/// offset is read as UTC, as Node does in the image (TZ unset); revisit if an install sets TZ.
pub fn instant(name: &str, value: Option<&Value>) -> Field<OffsetDateTime> {
    let invalid = || vec![format!("{name} must be a valid ISO 8601 date string")];
    let Some(Value::String(raw)) = value else {
        return Err(invalid());
    };
    let parsed = OffsetDateTime::parse(raw, &Iso8601::DEFAULT)
        .or_else(|_| PrimitiveDateTime::parse(raw, &Iso8601::DEFAULT).map(|at| at.assume_utc()))
        .or_else(|_| Date::parse(raw, &Iso8601::DEFAULT).map(|day| day.midnight().assume_utc()))
        .map_err(|_| invalid())?;
    let millis = parsed.millisecond();
    parsed.replace_millisecond(millis).map_err(|_| invalid())
}

/// `@Matches(/^\d{4}-\d{2}-\d{2}$/) @IsISO8601({ strict: true })`: a calendar day, kept as sent.
pub fn day(name: &str, value: Option<&Value>) -> Field<String> {
    let iso = format!("{name} must be a valid ISO 8601 date string");
    let pattern = format!("{name} must match /^\\d{{4}}-\\d{{2}}-\\d{{2}}$/ regular expression");
    let Some(Value::String(raw)) = value else {
        return Err(vec![iso, pattern]);
    };
    let shaped = raw.len() == 10
        && raw.bytes().enumerate().all(|(index, byte)| match index {
            4 | 7 => byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    if !shaped {
        // validator.js also takes other ISO forms the pattern refuses.
        let iso_ok = Date::parse(raw, &Iso8601::DEFAULT).is_ok()
            || OffsetDateTime::parse(raw, &Iso8601::DEFAULT).is_ok()
            || PrimitiveDateTime::parse(raw, &Iso8601::DEFAULT).is_ok();
        return Err(if iso_ok {
            vec![pattern]
        } else {
            vec![iso, pattern]
        });
    }
    Date::parse(raw, format_description!("[year]-[month]-[day]"))
        .map(|_| raw.clone())
        .map_err(|_| vec![iso])
}

/// `@IsInt() @Min(min) @Max(max)`.
pub fn integer(name: &str, value: Option<&Value>, min: i64, max: i64) -> Field<i32> {
    let number = value.and_then(Value::as_f64);
    let mut messages = Vec::new();
    if number.is_none_or(|n| n > max as f64) {
        messages.push(format!("{name} must not be greater than {max}"));
    }
    if number.is_none_or(|n| n < min as f64) {
        messages.push(format!("{name} must not be less than {min}"));
    }
    if number.is_none_or(|n| n.fract() != 0.0) {
        messages.push(format!("{name} must be an integer number"));
    }
    match number {
        // In range and whole: fits an i32.
        #[allow(clippy::cast_possible_truncation)]
        Some(n) if messages.is_empty() => Ok(n as i32),
        _ => Err(messages),
    }
}

/// `@IsBoolean()`.
pub fn boolean(name: &str, value: Option<&Value>) -> Field<bool> {
    value
        .and_then(Value::as_bool)
        .ok_or_else(|| vec![format!("{name} must be a boolean value")])
}

/// `@IsIn(allowed)`.
pub fn one_of(name: &str, value: Option<&Value>, allowed: &[&'static str]) -> Field<&'static str> {
    let given = value.and_then(Value::as_str);
    allowed
        .iter()
        .find(|candidate| Some(**candidate) == given)
        .copied()
        .ok_or_else(|| {
            vec![format!(
                "{name} must be one of the following values: {}",
                allowed.join(", ")
            )]
        })
}

/// validator.js' `isUUID(value, 'all')`: hyphenated, versions 1 to 8 with the RFC variant, nil
/// or max.
fn validator_uuid(raw: &str) -> Option<uuid::Uuid> {
    let lower = raw.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let all = lower == "00000000-0000-0000-0000-000000000000"
        || lower == "ffffffff-ffff-ffff-ffff-ffffffffffff"
        || (matches!(bytes.get(14), Some(b'1'..=b'8'))
            && matches!(bytes.get(19), Some(b'8' | b'9' | b'a' | b'b')));
    if all { hyphenated_uuid(raw) } else { None }
}

/// `@IsUUID()`: validator.js' `all` form, versions 1 to 8 with the RFC variant, nil or max.
pub fn uuid(name: &str, value: Option<&Value>) -> Field<uuid::Uuid> {
    value
        .and_then(Value::as_str)
        .and_then(validator_uuid)
        .ok_or_else(|| vec![format!("{name} must be a UUID")])
}

/// `@IsArray() @ArrayMaxSize(max) @ArrayUnique() @IsUUID('all', { each: true })`.
pub fn uuid_list(name: &str, value: Option<&Value>, max: usize) -> Field<Vec<uuid::Uuid>> {
    let each = format!("each value in {name} must be a UUID");
    let Some(Value::Array(items)) = value else {
        return Err(vec![
            each,
            format!("All {name}'s elements must be unique"),
            format!("{name} must contain no more than {max} elements"),
            format!("{name} must be an array"),
        ]);
    };
    let ids: Vec<Option<uuid::Uuid>> = items
        .iter()
        .map(|item| item.as_str().and_then(validator_uuid))
        .collect();
    let mut messages = Vec::new();
    if ids.iter().any(Option::is_none) {
        messages.push(each);
    }
    // Set semantics of `new Set(array)`: objects and arrays are never equal to one another.
    let primitive = |item: &&Value| !item.is_object() && !item.is_array();
    let duplicated = items
        .iter()
        .enumerate()
        .filter(|(_, item)| primitive(item))
        .any(|(index, item)| items.iter().skip(index + 1).any(|other| other == item));
    if duplicated {
        messages.push(format!("All {name}'s elements must be unique"));
    }
    if items.len() > max {
        messages.push(format!("{name} must contain no more than {max} elements"));
    }
    if messages.is_empty() {
        Ok(ids.into_iter().flatten().collect())
    } else {
        Err(messages)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn uuid_takes_validator_js_all_form_only() {
        let field = |value: Value| uuid("id", Some(&value)).is_ok();
        assert!(field(json!("6f1c2b4e-8d3a-4c5b-9e7f-0a1b2c3d4e5f")), "v4");
        assert!(
            field(json!("6F1C2B4E-8D3A-7C5B-AE7F-0A1B2C3D4E5F")),
            "v7, upper case"
        );
        assert!(field(json!("00000000-0000-0000-0000-000000000000")), "nil");
        assert!(
            !field(json!("00000000-0000-0000-0000-000000000001")),
            "version 0"
        );
        assert!(
            !field(json!("6f1c2b4e-8d3a-4c5b-1e7f-0a1b2c3d4e5f")),
            "NCS variant"
        );
        assert!(
            !field(json!("6f1c2b4e8d3a4c5b9e7f0a1b2c3d4e5f")),
            "simple form"
        );
        assert!(!field(json!(7)), "not a string");
        assert_eq!(
            uuid("id", None),
            Err(vec!["id must be a UUID".to_owned()]),
            "missing"
        );
    }

    #[test]
    fn js_trim_matches_javascript() {
        assert_eq!(js_trim("\u{feff} a \n"), "a", "BOM and spaces");
        assert_eq!(js_trim("\u{85}a"), "\u{85}a", "NEL is not JS white space");
    }

    #[test]
    fn text_follows_class_validator() {
        let field = |value: Value| text("text", Some(&value), 5, true, true);
        assert_eq!(field(json!("  ab ")), Ok("ab".to_owned()), "trimmed");
        assert_eq!(
            field(json!("   ")),
            Err(vec!["text should not be empty".to_owned()]),
            "blank"
        );
        assert_eq!(field(json!(5)).map_err(|m| m.len()), Err(2), "not a string");
        assert_eq!(field(Value::Null).map_err(|m| m.len()), Err(3), "null");
        assert!(field(json!("abcdef")).is_err(), "too long");
    }

    #[test]
    fn instant_reads_iso_8601_to_the_millisecond() {
        let at = |raw: &str| instant("at", Some(&json!(raw))).map(|at| at.unix_timestamp_nanos());
        assert_eq!(
            at("2026-11-30T09:00:00.000Z"),
            Ok(1_796_029_200_000_000_000),
            "Z"
        );
        assert_eq!(
            at("2026-11-30T10:00:00+01:00"),
            at("2026-11-30T09:00:00Z"),
            "offset"
        );
        assert_eq!(
            at("2026-11-30"),
            at("2026-11-30T00:00:00Z"),
            "a day is UTC midnight"
        );
        assert_eq!(
            at("2026-11-30T09:00:00.1239Z"),
            at("2026-11-30T09:00:00.123Z"),
            "millis"
        );
        assert!(at("soon").is_err(), "not a date");
        assert!(at("2026-02-30T09:00:00Z").is_err(), "strict: no such day");
        assert!(instant("at", None).is_err(), "missing");
    }

    #[test]
    fn day_needs_the_pattern_and_a_real_day() {
        let parsed = |value: Value| day("dueOn", Some(&value));
        assert_eq!(
            parsed(json!("2026-06-30")),
            Ok("2026-06-30".to_owned()),
            "a day"
        );
        assert_eq!(
            parsed(json!("2026-02-30")).map_err(|m| m.len()),
            Err(1),
            "no such day"
        );
        assert_eq!(
            parsed(json!("soon")).map_err(|m| m.len()),
            Err(2),
            "neither"
        );
        assert_eq!(
            parsed(json!(3)).map_err(|m| m.len()),
            Err(2),
            "not a string"
        );
    }

    #[test]
    fn integer_follows_class_validator() {
        let year = |value: Value| integer("year", Some(&value), 2000, 2100);
        assert_eq!(year(json!(2026)), Ok(2026), "in range");
        assert_eq!(
            year(json!(1999)),
            Err(vec!["year must not be less than 2000".to_owned()])
        );
        assert_eq!(
            year(json!(2026.5)),
            Err(vec!["year must be an integer number".to_owned()])
        );
        assert_eq!(year(json!("2026")).map_err(|m| m.len()), Err(3), "a string");
    }

    #[test]
    fn uuid_list_follows_class_validator() {
        let id = "0b8c1d1e-2f3a-4b5c-8d6e-7f8091a2b3c4";
        let list = |value: Value| uuid_list("itemIds", Some(&value), 2).map(|ids| ids.len());
        assert_eq!(list(json!([id])), Ok(1), "one id");
        // Version 0 and a non-RFC variant: validator.js' `all` refuses both.
        for odd in [
            "0b8c1d1e-2f3a-0b5c-8d6e-7f8091a2b3c4",
            "0b8c1d1e-2f3a-4b5c-cd6e-7f8091a2b3c4",
        ] {
            assert_eq!(
                list(json!([odd])).map_err(|m| m.len()),
                Err(1),
                "{odd}: not a validator uuid"
            );
        }
        assert_eq!(
            list(json!(["not-a-uuid"])).map_err(|m| m.len()),
            Err(1),
            "not a uuid"
        );
        assert_eq!(
            list(json!([id, id])).map_err(|m| m.len()),
            Err(1),
            "duplicate"
        );
        assert_eq!(
            list(json!([id, id, id])).map_err(|m| m.len()),
            Err(2),
            "too many"
        );
        assert_eq!(
            list(json!("x")).map_err(|m| m.len()),
            Err(4),
            "not an array"
        );
    }

    #[test]
    fn small_fields_follow_class_validator() {
        assert_eq!(boolean("done", Some(&json!(true))), Ok(true), "boolean");
        assert!(boolean("done", Some(&json!("yes"))).is_err(), "a string");
        assert_eq!(
            one_of("s", Some(&json!("b")), &["a", "b"]),
            Ok("b"),
            "allowed"
        );
        assert_eq!(
            one_of("s", Some(&json!("c")), &["a", "b"]),
            Err(vec![
                "s must be one of the following values: a, b".to_owned()
            ]),
            "refused"
        );
    }
}
