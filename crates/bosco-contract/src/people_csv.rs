//! Reading a manager's people CSV (port of `apps/api/src/people/people-csv.ts`): a header
//! naming exactly `display_name` and `email`, in any order, then one person per row, each
//! checked with the rules of the people routes. The database is not read here.

use std::collections::HashSet;

use bosco_db::csv::parse_csv;

use crate::validation::{Email, Name, js_trim};

/// Size bound of an import, in bytes: 1 MiB, far above the row cap of a real team (Nest's
/// `PEOPLE_CSV_MAX_BYTES`).
pub const PEOPLE_CSV_MAX_BYTES: usize = 1024 * 1024;

/// Most people rows in one file (Nest's `MAX_IMPORT_ROWS`).
pub const MAX_IMPORT_ROWS: usize = 5000;

/// Most problems one refusal lists (Nest's `MAX_PROBLEMS`).
pub const MAX_PROBLEMS: usize = 100;

/// Physical lines allowed, blank ones included: bounds what `parse_csv` materializes.
const MAX_IMPORT_LINES: usize = 2 * MAX_IMPORT_ROWS;

/// The only columns: a manager change goes through the handover.
const COLUMNS: [&str; 2] = ["display_name", "email"];

/// Stable codes, translated by the web app (Nest's `PeopleCsvProblemCode`); a problem never
/// quotes a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeopleCsvProblemCode {
    CsvSyntax,
    EmptyFile,
    InvalidHeader,
    TooManyRows,
    FieldCount,
    DisplayNameInvalid,
    EmailInvalid,
    EmailDuplicate,
    NotManaged,
}

impl PeopleCsvProblemCode {
    /// The code on the wire.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CsvSyntax => "csv_syntax",
            Self::EmptyFile => "empty_file",
            Self::InvalidHeader => "invalid_header",
            Self::TooManyRows => "too_many_rows",
            Self::FieldCount => "field_count",
            Self::DisplayNameInvalid => "display_name_invalid",
            Self::EmailInvalid => "email_invalid",
            Self::EmailDuplicate => "email_duplicate",
            Self::NotManaged => "not_managed",
        }
    }
}

/// One problem: the line of the file (1-based) and its code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeopleCsvProblem {
    pub line: usize,
    pub code: PeopleCsvProblemCode,
}

/// A valid row and the line it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PeopleCsvRow {
    pub line: usize,
    pub display_name: Name,
    pub email: Email,
}

/// The whole file is refused with these problems, at most [`MAX_PROBLEMS`] of them.
fn refuse(mut problems: Vec<PeopleCsvProblem>) -> Vec<PeopleCsvProblem> {
    problems.truncate(MAX_PROBLEMS);
    problems
}

fn one(line: usize, code: PeopleCsvProblemCode) -> Vec<PeopleCsvProblem> {
    vec![PeopleCsvProblem { line, code }]
}

/// Refuses a file padded with blank lines before `parse_csv` builds one record per line. The
/// separators `parse_csv` knows: CRLF, a lone CR, a lone LF.
fn reject_padded_file(text: &str) -> Result<(), Vec<PeopleCsvProblem>> {
    let mut breaks = 0;
    let mut bytes = text.bytes().peekable();
    while let Some(byte) = bytes.next() {
        let is_break = match byte {
            b'\r' => {
                bytes.next_if_eq(&b'\n');
                true
            }
            b'\n' => true,
            _ => false,
        };
        if is_break {
            breaks += 1;
            if breaks > MAX_IMPORT_LINES {
                return Err(one(breaks + 1, PeopleCsvProblemCode::TooManyRows));
            }
        }
    }
    Ok(())
}

/// Reads the file, or lists every problem found (at most [`MAX_PROBLEMS`]).
pub(crate) fn read_people_csv(text: &str) -> Result<Vec<PeopleCsvRow>, Vec<PeopleCsvProblem>> {
    reject_padded_file(text)?;
    let records =
        parse_csv(text).map_err(|error| one(error.line, PeopleCsvProblemCode::CsvSyntax))?;
    let mut records = records
        .into_iter()
        .filter(|record| !matches!(record.fields.as_slice(), [only] if js_trim(only).is_empty()));
    let Some(header) = records.next() else {
        return Err(one(1, PeopleCsvProblemCode::EmptyFile));
    };
    let names: Vec<String> = header
        .fields
        .iter()
        .map(|name| js_trim(name).to_lowercase())
        .collect();
    let exact = names.len() == COLUMNS.len()
        && COLUMNS
            .iter()
            .all(|column| names.iter().any(|name| name == column));
    if !exact {
        return Err(one(header.line, PeopleCsvProblemCode::InvalidHeader));
    }
    let body: Vec<_> = records.collect();
    if let Some(too_many) = body.get(MAX_IMPORT_ROWS) {
        return Err(one(too_many.line, PeopleCsvProblemCode::TooManyRows));
    }
    let column = |name: &str| names.iter().position(|candidate| candidate == name);
    let (name_at, email_at) = (column("display_name"), column("email"));

    let mut problems = Vec::new();
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    for record in body {
        let line = record.line;
        if record.fields.len() != names.len() {
            problems.push(PeopleCsvProblem {
                line,
                code: PeopleCsvProblemCode::FieldCount,
            });
            continue;
        }
        let value = |at: Option<usize>| {
            at.and_then(|index| record.fields.get(index))
                .map_or("", String::as_str)
        };
        // On the raw value, so a duplicate of an invalid row is reported too.
        let key = js_trim(value(email_at)).to_lowercase();
        if !key.is_empty() && seen.contains(&key) {
            problems.push(PeopleCsvProblem {
                line,
                code: PeopleCsvProblemCode::EmailDuplicate,
            });
        }
        seen.insert(key);
        match (Name::parse(value(name_at)), Email::parse(value(email_at))) {
            (Ok(display_name), Ok(email)) => rows.push(PeopleCsvRow {
                line,
                display_name,
                email,
            }),
            (name, email) => {
                if name.is_err() {
                    problems.push(PeopleCsvProblem {
                        line,
                        code: PeopleCsvProblemCode::DisplayNameInvalid,
                    });
                }
                if email.is_err() {
                    problems.push(PeopleCsvProblem {
                        line,
                        code: PeopleCsvProblemCode::EmailInvalid,
                    });
                }
            }
        }
    }
    if problems.is_empty() {
        Ok(rows)
    } else {
        Err(refuse(problems))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PeopleCsvProblemCode::*;

    fn problems(text: &str) -> Vec<(usize, PeopleCsvProblemCode)> {
        read_people_csv(text)
            .unwrap_err()
            .into_iter()
            .map(|problem| (problem.line, problem.code))
            .collect()
    }

    #[test]
    fn reads_rows_in_any_column_order_trimmed() {
        let rows = read_people_csv(
            "email,display_name\r\nTARGET@example.test,T\r\nn@example.test,  N  \r\n",
        )
        .unwrap();
        let read: Vec<_> = rows
            .iter()
            .map(|row| (row.line, row.display_name.as_str(), row.email.as_str()))
            .collect();
        assert_eq!(
            read,
            [(2, "T", "TARGET@example.test"), (3, "N", "n@example.test")],
            "rows"
        );
    }

    #[test]
    fn applies_the_people_rules_line_by_line() {
        let text = [
            "display_name,email",
            "Spoof\u{202e},a@example.test",
            "---,b@example.test",
            &format!("{},c@example.test", "x".repeat(201)),
            "Dots,d..d@example.test",
            "Dup,A@example.test",
            "Short",
            "",
        ]
        .join("\n");
        assert_eq!(
            problems(&text),
            [
                (2, DisplayNameInvalid),
                (3, DisplayNameInvalid),
                (4, DisplayNameInvalid),
                (5, EmailInvalid),
                (6, EmailDuplicate),
                (7, FieldCount),
            ],
            "one problem per broken rule"
        );
    }

    #[test]
    fn reports_both_fields_of_one_row_name_first() {
        assert_eq!(
            problems("display_name,email\n---,nope\n"),
            [(2, DisplayNameInvalid), (2, EmailInvalid)],
            "both fields"
        );
    }

    #[test]
    fn refuses_a_header_that_is_not_exactly_the_two_columns() {
        for header in [
            "display_name,email,manager_email",
            "display_name",
            "name,email",
        ] {
            assert_eq!(
                problems(&format!("{header}\nNew,new@example.test\n")),
                [(1, InvalidHeader)],
                "{header}"
            );
        }
        assert!(
            read_people_csv(" Display_Name , EMAIL \n")
                .unwrap()
                .is_empty(),
            "header names are trimmed and case-insensitive"
        );
    }

    #[test]
    fn reports_a_syntax_error_and_an_empty_file_with_their_line() {
        assert_eq!(
            problems("display_name,email\n\"open,a@example.test\n"),
            [(2, CsvSyntax)],
            "syntax"
        );
        assert_eq!(problems(""), [(1, EmptyFile)], "empty");
        assert_eq!(problems(" \n\n"), [(1, EmptyFile)], "blank lines only");
    }

    #[test]
    fn refuses_more_than_5000_rows() {
        let rows: Vec<String> = (0..5001)
            .map(|i| format!("P{i},p{i}@example.test"))
            .collect();
        let text = format!("display_name,email\n{}", rows.join("\n"));
        assert_eq!(problems(&text), [(5002, TooManyRows)], "row 5001");
        let rows: Vec<String> = (0..5000)
            .map(|i| format!("P{i},p{i}@example.test"))
            .collect();
        let text = format!("display_name,email\n{}", rows.join("\n"));
        assert_eq!(
            read_people_csv(&text).unwrap().len(),
            5000,
            "5000 rows pass"
        );
    }

    #[test]
    fn refuses_a_file_padded_with_blank_lines_whatever_the_separator() {
        for separator in ["\n", "\r", "\r\n"] {
            let text = format!("display_name,email{}", separator.repeat(10_001));
            assert_eq!(problems(&text), [(10_002, TooManyRows)], "{separator:?}");
        }
        let text = format!("display_name,email{}", "\n".repeat(10_000));
        assert!(
            read_people_csv(&text).unwrap().is_empty(),
            "10000 breaks pass"
        );
    }

    #[test]
    fn reports_an_empty_email_as_invalid_never_as_a_duplicate() {
        assert_eq!(
            problems("display_name,email\nA,\nB,  \n"),
            [(2, EmailInvalid), (3, EmailInvalid)],
            "empty emails"
        );
    }

    #[test]
    fn lists_at_most_100_problems() {
        let rows = "---,x\n".repeat(150);
        assert_eq!(
            read_people_csv(&format!("display_name,email\n{rows}"))
                .unwrap_err()
                .len(),
            MAX_PROBLEMS,
            "truncated"
        );
    }

    #[test]
    fn every_code_has_its_wire_name() {
        let codes = [
            (CsvSyntax, "csv_syntax"),
            (EmptyFile, "empty_file"),
            (InvalidHeader, "invalid_header"),
            (TooManyRows, "too_many_rows"),
            (FieldCount, "field_count"),
            (DisplayNameInvalid, "display_name_invalid"),
            (EmailInvalid, "email_invalid"),
            (EmailDuplicate, "email_duplicate"),
            (NotManaged, "not_managed"),
        ];
        for (code, wire) in codes {
            assert_eq!(code.as_str(), wire, "{code:?}");
        }
    }
}
