//! The field rules of the people and teams bodies, as Nest's class-validator applies them
//! (`apps/api/src/people/display-name.ts`, `people.dto.ts`, `teams.dto.ts`). A [`Name`] or an
//! [`Email`] exists only once its rules held, so a service cannot be handed an unchecked value.

use std::sync::LazyLock;

use regex::Regex;

/// Longest person or team name, in UTF-16 code units as JavaScript counts (Nest's
/// `DISPLAY_NAME_MAX_LENGTH`; `TeamNameBody` uses the same 200).
pub const DISPLAY_NAME_MAX_LENGTH: usize = 200;

/// Longest email (Nest's `@MaxLength(320)`).
pub const EMAIL_MAX_LENGTH: usize = 320;

/// Nest's `NO_CONTROL_CHARACTER`: no control or format character (bidi marks and overrides,
/// zero-width and tag characters) and no line separator, except ZWNJ and ZWJ, which some
/// scripts need in names.
const NO_CONTROL_CHARACTER: &str = r"^(?:[^\p{Cc}\p{Cf}\p{Zl}\p{Zp}]|[\x{200c}\x{200d}])*$";

/// Nest's `HAS_LETTER_OR_NUMBER`: a name of only joiners, blank symbols or marks displays as
/// empty.
const HAS_LETTER_OR_NUMBER: &str = r"[\p{L}\p{N}]";

static NO_CONTROL: LazyLock<Result<Regex, regex::Error>> =
    LazyLock::new(|| Regex::new(NO_CONTROL_CHARACTER));
static LETTER_OR_NUMBER: LazyLock<Result<Regex, regex::Error>> =
    LazyLock::new(|| Regex::new(HAS_LETTER_OR_NUMBER));

/// Fails closed: a pattern that did not compile matches nothing (a unit test compiles both).
fn matches(pattern: &LazyLock<Result<Regex, regex::Error>>, value: &str) -> bool {
    pattern.as_ref().is_ok_and(|regex| regex.is_match(value))
}

/// JavaScript's `String.prototype.trim`: its whitespace set is not Rust's (U+FEFF is trimmed,
/// U+0085 is not).
pub(crate) fn js_trim(value: &str) -> &str {
    value.trim_matches(|c: char| {
        matches!(
            c,
            '\u{9}'..='\u{d}'
                | ' '
                | '\u{a0}'
                | '\u{1680}'
                | '\u{2000}'..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
        )
    })
}

/// A rule a name broke, in the order Nest declares them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameRule {
    /// `@IsNotEmpty`: empty once trimmed.
    Empty,
    /// `@MaxLength(200)`.
    TooLong,
    /// `@Matches(NO_CONTROL_CHARACTER)`.
    ControlCharacter,
    /// `@Matches(HAS_LETTER_OR_NUMBER)`.
    NoLetterOrNumber,
}

/// A person's display name or a team name: trimmed, every rule held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name(String);

impl Name {
    /// Trims `raw` and checks it; every broken rule is listed, as class-validator does.
    pub fn parse(raw: &str) -> Result<Self, Vec<NameRule>> {
        let name = js_trim(raw);
        let broken: Vec<NameRule> = [
            (name.is_empty(), NameRule::Empty),
            (
                name.encode_utf16().count() > DISPLAY_NAME_MAX_LENGTH,
                NameRule::TooLong,
            ),
            (!matches(&NO_CONTROL, name), NameRule::ControlCharacter),
            (
                !matches(&LETTER_OR_NUMBER, name),
                NameRule::NoLetterOrNumber,
            ),
        ]
        .into_iter()
        .filter_map(|(failed, rule)| failed.then_some(rule))
        .collect();
        if broken.is_empty() {
            Ok(Self(name.to_owned()))
        } else {
            Err(broken)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A rule an email broke, in the order Nest declares them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmailRule {
    /// `@IsEmail()` (validator.js `isEmail`, default options).
    NotEmail,
    /// `@Matches(ASCII_EMAIL)`: printable ASCII only, so JavaScript's and Postgres' lower case
    /// agree.
    NotAscii,
    /// `@MaxLength(320)`.
    TooLong,
}

/// An email: trimmed, every rule held. Not lower-cased: the database compares
/// case-insensitively.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Email(String);

impl Email {
    /// Trims `raw` and checks it; every broken rule is listed, as class-validator does.
    pub fn parse(raw: &str) -> Result<Self, Vec<EmailRule>> {
        let email = js_trim(raw);
        let ascii = !email.is_empty() && email.bytes().all(|byte| (b'!'..=b'~').contains(&byte));
        let broken: Vec<EmailRule> = [
            (!is_email(email), EmailRule::NotEmail),
            (!ascii, EmailRule::NotAscii),
            (
                email.encode_utf16().count() > EMAIL_MAX_LENGTH,
                EmailRule::TooLong,
            ),
        ]
        .into_iter()
        .filter_map(|(failed, rule)| failed.then_some(rule))
        .collect();
        if broken.is_empty() {
            Ok(Self(email.to_owned()))
        } else {
            Err(broken)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// validator.js 13 `isEmail` with its default options, for the printable ASCII emails the
/// ASCII rule lets through. shortcut: the non-ASCII branches (UTF-8 local parts and domains)
/// answer false, which only changes which rules a non-ASCII email breaks, never whether it
/// passes; port them if the ASCII rule is ever dropped.
fn is_email(email: &str) -> bool {
    if !email.is_ascii() || email.len() > 254 {
        return false;
    }
    let Some((user, domain)) = email.rsplit_once('@') else {
        return false;
    };
    if user.len() > 64 || domain.len() > 254 || !is_fqdn(domain) {
        return false;
    }
    if user.len() >= 2 && user.starts_with('"') && user.ends_with('"') {
        return is_quoted_user(user.get(1..user.len() - 1).unwrap_or(""));
    }
    // validator.js also takes a lone `"` as an empty quoted user.
    if user == "\"" {
        return true;
    }
    user.split('.').all(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-/=?^_`{|}~".contains(&byte))
    })
}

/// validator.js `quotedEmailUserUtf8` on ASCII (the caller checked it is ASCII): any character
/// but NUL, `"` and `\`, or a backslash before any character but NUL and LF.
fn is_quoted_user(user: &str) -> bool {
    let mut bytes = user.bytes();
    while let Some(byte) = bytes.next() {
        match byte {
            b'\\' => match bytes.next() {
                Some(escaped) if escaped != 0 && escaped != b'\n' => {}
                _ => return false,
            },
            b'"' | 0 => return false,
            _ => {}
        }
    }
    true
}

/// validator.js `isFQDN` with `require_tld`, no underscores, no trailing dot, no wildcard, no
/// numeric TLD, on ASCII.
fn is_fqdn(domain: &str) -> bool {
    let parts: Vec<&str> = domain.split('.').collect();
    let Some(tld) = parts.last() else {
        return false;
    };
    let alpha_tld = tld.len() >= 2 && tld.bytes().all(|byte| byte.is_ascii_alphabetic());
    let punycode_tld = tld.len() >= 4
        && tld
            .get(..2)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("xn"))
        && tld
            .bytes()
            .skip(2)
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
    if parts.len() < 2 || !(alpha_tld || punycode_tld) {
        return false;
    }
    parts.iter().all(|part| {
        !part.is_empty()
            && part.len() <= 63
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            && !part.starts_with('-')
            && !part.ends_with('-')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_patterns_compile() {
        assert!(NO_CONTROL.is_ok(), "NO_CONTROL_CHARACTER compiles");
        assert!(LETTER_OR_NUMBER.is_ok(), "HAS_LETTER_OR_NUMBER compiles");
    }

    #[test]
    fn trims_as_javascript_does() {
        assert_eq!(
            js_trim("\u{feff} a \u{3000}"),
            "a",
            "BOM and ideographic space"
        );
        assert_eq!(js_trim("\u{85}a"), "\u{85}a", "NEL is not JS whitespace");
    }

    #[test]
    fn accepts_names_the_people_routes_accept() {
        for raw in [
            "  Alpha  ",
            "Mi\u{200c}Alpha",
            "\u{e9}lodie",
            "7",
            &"x".repeat(200),
        ] {
            assert!(Name::parse(raw).is_ok(), "{raw:?} is a valid name");
        }
        assert_eq!(
            Name::parse("  Alpha  ").unwrap().as_str(),
            "Alpha",
            "trimmed"
        );
    }

    #[test]
    fn refuses_names_the_people_routes_refuse() {
        let cases: [(&str, &[NameRule]); 11] = [
            ("   ", &[NameRule::Empty, NameRule::NoLetterOrNumber]),
            ("X\u{7}", &[NameRule::ControlCharacter]),
            ("X\u{202e}", &[NameRule::ControlCharacter]),
            ("X\u{200f}", &[NameRule::ControlCharacter]),
            ("X\u{e0041}", &[NameRule::ControlCharacter]),
            ("X\u{2028}Y", &[NameRule::ControlCharacter]),
            ("\u{200d}", &[NameRule::NoLetterOrNumber]),
            ("\u{2800}", &[NameRule::NoLetterOrNumber]),
            ("---", &[NameRule::NoLetterOrNumber]),
            ("- \u{200d} -", &[NameRule::NoLetterOrNumber]),
            ("Spoof\u{202e}", &[NameRule::ControlCharacter]),
        ];
        for (raw, rules) in cases {
            assert_eq!(Name::parse(raw), Err(rules.to_vec()), "{raw:?}");
        }
        assert_eq!(
            Name::parse(&"x".repeat(201)),
            Err(vec![NameRule::TooLong]),
            "201 characters"
        );
        // 101 astral letters are 202 UTF-16 units: JavaScript counts units, not characters.
        assert_eq!(
            Name::parse(&"\u{1d400}".repeat(101)),
            Err(vec![NameRule::TooLong]),
            "length in UTF-16 units"
        );
    }

    #[test]
    fn accepts_emails_validator_js_accepts() {
        for raw in [
            "alpha@example.test",
            " Other@Example.TEST ",
            "a.b+c@sub.example.test",
            "x@example.xn--p1ai",
            "\"quoted.user\"@example.test",
            "\"a@b\"@example.test",
            "o'brien@example.test",
            // validator.js reads a lone quote as an empty quoted user.
            "\"@example.test",
        ] {
            assert!(Email::parse(raw).is_ok(), "{raw:?} is a valid email");
        }
        assert_eq!(
            Email::parse(" Other@Example.TEST ").unwrap().as_str(),
            "Other@Example.TEST",
            "trimmed, case kept"
        );
    }

    #[test]
    fn refuses_emails_validator_js_refuses() {
        for raw in [
            "",
            "not-an-email",
            "nope",
            "d..d@example.test",
            ".a@example.test",
            "a@example",
            "a@example.t",
            "a@example.123",
            "a@-example.test",
            "a@exa_mple.test",
            "a@example.test.",
            "a@[127.0.0.1]",
            "a b@example.test",
            "Name <a@example.test>",
            &format!("{}@example.test", "a".repeat(65)),
            &format!("a@{}.test", "b".repeat(64)),
        ] {
            assert!(
                Email::parse(raw)
                    .unwrap_err()
                    .contains(&EmailRule::NotEmail),
                "{raw:?} is not an email"
            );
        }
        for raw in ["j\u{fc}rgen@example.test", "zo\u{e9}@example.test"] {
            assert!(
                Email::parse(raw)
                    .unwrap_err()
                    .contains(&EmailRule::NotAscii),
                "{raw:?} is not ASCII"
            );
        }
    }
}
