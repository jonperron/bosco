//! CSV and people CSV parsing, case for case with `packages/db/test/csv.test.ts` and
//! `packages/db/test/people-import.test.ts`. No database.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use bosco_db::csv::{CsvSyntaxError, parse_csv};
use bosco_db::people_import::{PeopleCsvError, PeopleCsvProblem, PeopleCsvRow, parse_people_csv};

fn fields(text: &str) -> Vec<Vec<String>> {
    parse_csv(text)
        .unwrap()
        .into_iter()
        .map(|record| record.fields)
        .collect()
}

fn strings(rows: &[&[&str]]) -> Vec<Vec<String>> {
    rows.iter()
        .map(|row| row.iter().map(|field| (*field).to_owned()).collect())
        .collect()
}

#[test]
fn splits_records_on_crlf_lf_or_cr_and_ignores_one_trailing_line_break() {
    assert_eq!(
        fields("a,b\r\nc,d\r\n"),
        strings(&[&["a", "b"], &["c", "d"]])
    );
    assert_eq!(fields("a,b\nc,d"), strings(&[&["a", "b"], &["c", "d"]]));
    assert_eq!(fields("a\rb\r"), strings(&[&["a"], &["b"]]));
}

#[test]
fn keeps_empty_fields_including_a_trailing_one() {
    assert_eq!(fields("a,,c\n,\n"), strings(&[&["a", "", "c"], &["", ""]]));
}

#[test]
fn reads_quoted_fields_holding_commas_line_breaks_and_doubled_quotes() {
    assert_eq!(
        fields("\"a,b\",\"line\r\nbreak\",\"say \"\"hi\"\"\",\"\"\n"),
        strings(&[&["a,b", "line\r\nbreak", "say \"hi\"", ""]])
    );
}

#[test]
fn numbers_each_record_by_the_line_it_starts_on() {
    let lines = |text: &str| -> Vec<usize> {
        parse_csv(text)
            .unwrap()
            .iter()
            .map(|record| record.line)
            .collect()
    };
    assert_eq!(lines("h\n\"two\nlines\"\nnext\n"), [1, 2, 4]);
    assert_eq!(lines("h\r\"two\rlines\"\rnext"), [1, 2, 4]);
}

#[test]
fn returns_no_record_for_an_empty_text_and_skips_a_byte_order_mark() {
    assert_eq!(parse_csv("").unwrap(), []);
    assert_eq!(fields("\u{FEFF}a,b\n"), strings(&[&["a", "b"]]));
}

#[test]
fn rejects_syntax_errors_with_their_line_number() {
    for (case, text, line) in [
        ("an unterminated quoted field", "a\n\"open,b\n", 2),
        ("a quote inside an unquoted field", "a\nb\"c\n", 2),
        ("text after a closing quote", "a\n\"b\"c\n", 2),
    ] {
        let error: CsvSyntaxError = parse_csv(text).expect_err(case);
        assert_eq!(error.line, line, "{case}");
    }
}

// Fictitious records on the reserved example.com domain (RFC 2606).
const HEADER: &str = "display_name,email,manager_email";

fn problems_of(text: &str) -> Vec<PeopleCsvProblem> {
    parse_people_csv(text)
        .expect_err("expected the file to be rejected")
        .problems
}

fn problem(line: usize, message: &str) -> PeopleCsvProblem {
    PeopleCsvProblem {
        line,
        message: message.to_owned(),
    }
}

fn row(line: usize, display_name: &str, email: &str, manager: Option<&str>) -> PeopleCsvRow {
    PeopleCsvRow {
        line,
        display_name: display_name.to_owned(),
        email: email.to_owned(),
        manager_email: manager.map(str::to_owned),
    }
}

#[test]
fn reads_rows_trimming_values_and_treating_an_empty_manager_as_none() {
    let rows = parse_people_csv(&format!(
        "{HEADER}\r\n Ada Alpha , ada@example.com ,\r\n\"Bo, Beta\",bo@example.com,ADA@example.com\r\n"
    ))
    .unwrap();
    assert_eq!(
        rows,
        [
            row(2, "Ada Alpha", "ada@example.com", None),
            row(3, "Bo, Beta", "bo@example.com", Some("ADA@example.com")),
        ]
    );
}

#[test]
fn accepts_columns_in_any_order_and_case_without_the_optional_manager_column() {
    assert_eq!(
        parse_people_csv("EMAIL,Display_Name\nada@example.com,Ada\n").unwrap(),
        [row(2, "Ada", "ada@example.com", None)]
    );
}

#[test]
fn accepts_a_header_with_no_rows_and_skips_blank_lines() {
    assert_eq!(parse_people_csv(&format!("{HEADER}\n")).unwrap(), []);
    let rows = parse_people_csv(&format!("{HEADER}\n\nAda,ada@example.com,\n")).unwrap();
    assert_eq!(rows.len(), 1);
}

#[test]
fn rejects_an_empty_file() {
    let problems = problems_of("");
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].line, 1);
    assert!(problems[0].message.contains("header"), "{problems:?}");
}

#[test]
fn rejects_missing_unknown_and_repeated_columns() {
    assert_eq!(
        problems_of("display_name\nAda\n"),
        [problem(1, "missing column email")]
    );
    assert_eq!(
        problems_of("display_name,email,team\n"),
        [problem(1, "unknown column 3")]
    );
    assert_eq!(
        problems_of("display_name,email,email\n"),
        [problem(1, "repeated column email")]
    );
}

#[test]
fn never_echoes_header_cells_so_a_file_without_a_header_leaks_no_data_row() {
    let messages: Vec<String> = problems_of("Ada Alpha,secret@example.com,\n")
        .into_iter()
        .map(|problem| problem.message)
        .collect();
    assert_eq!(
        messages,
        [
            "missing column display_name",
            "missing column email",
            "unknown column 1",
            "unknown column 2",
            "unknown column 3",
        ]
    );
}

#[test]
fn shows_at_most_20_problems_in_the_message_and_keeps_them_all_on_the_error() {
    let rows: Vec<String> = (0..25)
        .map(|index| format!(",p{index}@example.com,"))
        .collect();
    let error: PeopleCsvError =
        parse_people_csv(&format!("{HEADER}\n{}", rows.join("\n"))).unwrap_err();
    assert_eq!(error.problems.len(), 25);
    assert!(
        error
            .to_string()
            .ends_with("line 21: display_name is empty\n...and 5 more"),
        "{error}"
    );
}

#[test]
fn lists_every_invalid_line_at_once() {
    let text = [
        HEADER,
        "Ada,ada@example.com,",
        ",empty-name@example.com,",
        "No Email,,",
        "Bad,not-an-email,",
        "Bad Manager,bm@example.com,nope",
        "Self,self@example.com,SELF@example.com",
        "Copy,Ada@Example.com,",
        "Short,short@example.com",
    ]
    .join("\n");
    assert_eq!(
        problems_of(&text),
        [
            problem(3, "display_name is empty"),
            problem(4, "email is empty"),
            problem(5, "email is malformed"),
            problem(6, "manager_email is malformed"),
            problem(7, "a person cannot be their own manager"),
            problem(8, "email duplicates line 2"),
            problem(9, "expected 3 fields, found 2"),
        ]
    );
}

#[test]
fn rejects_emails_outside_ascii_which_postgres_may_case_fold_differently() {
    assert_eq!(
        problems_of(&format!(
            "{HEADER}\nZoe,zoé@example.com,\nYan,yan@example.com,İa@example.com\n"
        )),
        [
            problem(2, "email is malformed"),
            problem(3, "manager_email is malformed"),
        ]
    );
}

#[test]
fn rejects_control_characters_in_a_display_name() {
    assert_eq!(
        problems_of(&format!(
            "{HEADER}\nA\u{0}da,ada@example.com,\n\"B\to\",bo@example.com,\n"
        )),
        [
            problem(2, "display_name has a control character"),
            problem(3, "display_name has a control character"),
        ]
    );
}

#[test]
fn reports_a_csv_syntax_error_with_its_line() {
    assert_eq!(
        problems_of(&format!("{HEADER}\nAda,ada@example.com,\n\"open,x,y\n")),
        [problem(3, "unterminated quoted field")]
    );
}

#[test]
fn names_the_lines_in_the_error_message_but_no_value_from_the_file() {
    let error = parse_people_csv(&format!(
        "{HEADER}\nAda,secret@example.com,\nAda,secret@example.com,\n"
    ))
    .unwrap_err();
    let printed = format!("{error} {error:?}");
    assert!(
        printed.contains("line 3: email duplicates line 2"),
        "{printed}"
    );
    assert!(!printed.contains("secret"), "{printed}");
}

// Rust-only: the shape check and trimming the regexes and String.trim() give in TypeScript.
#[test]
fn checks_the_email_shape_as_the_typescript_pattern_does() {
    let accepted = ["a@b.c", "a.b+c@d-e.fg", "a@b.c.d", "a@.b.c", "a@b..c"];
    let rejected = [
        "a@b", "a@b.", "a@.b", "@b.c", "a@@b.c", "a b@c.d", "a@b@c.d",
    ];
    for email in accepted {
        let text = format!("{HEADER}\nA,{email},\n");
        assert!(
            parse_people_csv(&text).is_ok(),
            "{email} should be accepted"
        );
    }
    for email in rejected {
        let text = format!("{HEADER}\nA,{email},\n");
        assert_eq!(
            problems_of(&text),
            [problem(2, "email is malformed")],
            "{email}"
        );
    }
}

#[test]
fn trims_as_javascript_does() {
    // U+FEFF and U+00A0 are trimmed by String.trim(); U+0085 is not.
    let rows = parse_people_csv(&format!(
        "{HEADER}\n\u{FEFF}\u{A0}Ada\u{A0},ada@example.com,\n\u{85}Bo,bo@example.com,\n"
    ))
    .unwrap();
    let names: Vec<&str> = rows.iter().map(|row| row.display_name.as_str()).collect();
    assert_eq!(names, ["Ada", "\u{85}Bo"]);
}
