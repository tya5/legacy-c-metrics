//! A reader for the table of `--format html` (ADR-048): the cells of `<table id="NAME">`
//! with the five entities of the writer undone. Anything else the writer does not
//! produce (an unknown tag, an unescaped `<` or `&` in a cell) fails the test.

pub(super) struct Table {
    pub(super) header: Vec<String>,
    pub(super) rows: Vec<Vec<String>>,
}

/// The text of a cell: the elements of a list are on lines of their own.
fn cell(text: &str) -> String {
    let lines: Vec<String> = text.split("<br>").map(unescape).collect();
    lines.join("\n")
}

fn unescape(text: &str) -> String {
    assert!(
        !text.contains('<') && !text.contains('"') && !text.contains('\''),
        "unescaped: {text}"
    );
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let (entity, replacement) = [
            ("&amp;", "&"),
            ("&lt;", "<"),
            ("&gt;", ">"),
            ("&quot;", "\""),
            ("&#39;", "'"),
        ]
        .into_iter()
        .find(|(entity, _)| rest.starts_with(entity))
        .unwrap_or_else(|| panic!("a bare & in {text}"));
        out.push_str(replacement);
        rest = &rest[entity.len()..];
    }
    out.push_str(rest);
    out
}

/// The table with the id `name`, if the document has one.
pub(super) fn parse(document: &str, name: &str) -> Option<Table> {
    let start = document.find(&format!("<table id=\"{name}\">\n"))?;
    let body = &document[start..];
    let body = &body[..body.find("</table>").expect("a table is closed")];
    let mut records: Vec<Vec<String>> = Vec::new();
    for line in body.lines().skip(1) {
        let line = line.strip_prefix("<tr>").expect("a row");
        let line = line.strip_suffix("</tr>").expect("a row is closed");
        let mut cells = Vec::new();
        let mut rest = line;
        while !rest.is_empty() {
            let tag = if rest.starts_with("<th>") { "th" } else { "td" };
            let inner = rest.strip_prefix(&format!("<{tag}>")).expect("a cell");
            let end = inner.find(&format!("</{tag}>")).expect("a cell is closed");
            cells.push(cell(&inner[..end]));
            rest = &inner[end + tag.len() + 3..];
        }
        records.push(cells);
    }
    let header = records.remove(0);
    for row in &records {
        assert_eq!(row.len(), header.len(), "{row:?}");
    }
    Some(Table {
        header,
        rows: records,
    })
}
