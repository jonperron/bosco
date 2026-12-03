//! RFC 4180 CSV parsing (port of `packages/db/src/csv.ts`).

/// One CSV record and the line of the file it starts on (1-based).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsvRecord {
    pub line: usize,
    pub fields: Vec<String>,
}

/// A malformed file: the line and a reason that quotes nothing from it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("line {line}: {reason}")]
pub struct CsvSyntaxError {
    pub line: usize,
    pub reason: &'static str,
}

/// Parses RFC 4180 CSV: comma-separated, records ending in CRLF (LF or CR also accepted),
/// fields optionally quoted, a doubled quote standing for one quote. Strict on stray quotes.
pub fn parse_csv(text: &str) -> Result<Vec<CsvRecord>, CsvSyntaxError> {
    let mut records = Vec::new();
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut closed_quote = false;
    let mut line = 1;
    let mut record_line = 1;

    // A leading byte order mark, as spreadsheet exports write it, is not data.
    let mut chars = text
        .strip_prefix('\u{FEFF}')
        .unwrap_or(text)
        .chars()
        .peekable();
    while let Some(char) = chars.next() {
        if quoted {
            if char == '"' && chars.peek() == Some(&'"') {
                field.push('"');
                chars.next();
            } else if char == '"' {
                quoted = false;
                closed_quote = true;
            } else {
                // A line break inside quotes: CRLF counts once, a lone CR or LF once each.
                if char == '\n' || (char == '\r' && chars.peek() != Some(&'\n')) {
                    line += 1;
                }
                field.push(char);
            }
        } else if char == ',' {
            fields.push(std::mem::take(&mut field));
            closed_quote = false;
        } else if char == '\r' || char == '\n' {
            if char == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            fields.push(std::mem::take(&mut field));
            records.push(CsvRecord {
                line: record_line,
                fields: std::mem::take(&mut fields),
            });
            closed_quote = false;
            line += 1;
            record_line = line;
        } else if char == '"' {
            if !field.is_empty() || closed_quote {
                return Err(CsvSyntaxError {
                    line,
                    reason: "unexpected quote",
                });
            }
            quoted = true;
        } else {
            if closed_quote {
                return Err(CsvSyntaxError {
                    line,
                    reason: "text after a closing quote",
                });
            }
            field.push(char);
        }
    }
    if quoted {
        return Err(CsvSyntaxError {
            line: record_line,
            reason: "unterminated quoted field",
        });
    }
    // A final line break ends the last record; nothing follows it.
    if !field.is_empty() || !fields.is_empty() || closed_quote {
        fields.push(field);
        records.push(CsvRecord {
            line: record_line,
            fields,
        });
    }
    Ok(records)
}
