//! A reader for the CSV that `--format csv` writes (RFC 4180, ADR-038): the fields
//! are separated by commas and the records by CRLF; a field in double quotes may
//! hold commas, CR, LF and doubled quotes. A bare CR or LF outside quotes, or text
//! after a closing quote, is a fault of the writer and fails the test.

pub(super) struct Table {
    pub(super) header: Vec<String>,
    pub(super) rows: Vec<Vec<String>>,
}

impl Table {
    /// The fields of the column `name` of every row.
    pub(super) fn column(&self, name: &str) -> Vec<&str> {
        let at = self
            .header
            .iter()
            .position(|column| column == name)
            .unwrap_or_else(|| panic!("no column {name} in {:?}", self.header));
        self.rows.iter().map(|row| row[at].as_str()).collect()
    }
}

pub(super) fn parse(bytes: &[u8]) -> Table {
    let text = std::str::from_utf8(bytes).expect("UTF-8");
    assert!(!text.starts_with('\u{feff}'), "no BOM");
    assert!(text.ends_with("\r\n"), "every record ends with CRLF");
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut record = Vec::new();
    let mut field = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if field.is_empty() => loop {
                match chars.next().expect("a quoted field is closed") {
                    '"' if chars.peek() == Some(&'"') => {
                        chars.next();
                        field.push('"');
                    }
                    '"' => {
                        assert!(
                            matches!(chars.peek(), Some(',' | '\r')),
                            "text after a closing quote"
                        );
                        break;
                    }
                    other => field.push(other),
                }
            },
            ',' => record.push(std::mem::take(&mut field)),
            '\r' => {
                assert_eq!(chars.next(), Some('\n'), "a bare CR");
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
            }
            '\n' => panic!("a bare LF"),
            '"' => panic!("a quote inside an unquoted field"),
            other => field.push(other),
        }
    }
    let header = records.remove(0);
    for row in &records {
        assert_eq!(row.len(), header.len(), "{row:?}");
    }
    Table {
        header,
        rows: records,
    }
}
