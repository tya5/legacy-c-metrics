//! HTML output (ADR-048): the table of the CSV (ADR-038) in one self-contained HTML5
//! document. The columns, the rows and the cell strings are the CSV's own
//! (`csv::Column`, `csv::field`); only the writer differs: every table has its
//! columns of entity IDs after the others, and the table of the rows begins with
//! the file and the name (ADR-121). No script, no external resource, no link, no
//! generation time: the same input gives the same bytes.

use std::io::{self, BufWriter, Write};
use std::process::ExitCode;

use serde_json::Value;

use crate::csv::{Column, Producer, conclude, field, lookup};
use crate::rows::Stop;

/// What surrounds the table of one command.
pub(crate) struct Document {
    /// The command as the user typed it, for the heading: `lcm report`.
    pub(crate) command: &'static str,
    /// The heading over the table of the rows, where other tables come before it.
    pub(crate) rows_title: Option<&'static str>,
    /// The summary: (label, value), in order.
    pub(crate) summary: Vec<(&'static str, String)>,
    /// The warnings of the CSV's stderr, with their codes: (code, message).
    pub(crate) warnings: Vec<(String, String)>,
    /// Tables before the rows (ADR-086).
    pub(crate) before: Vec<Section>,
    /// Tables after the rows and the warnings (the gate's rules).
    pub(crate) sections: Vec<Section>,
}

/// A small table: a title, the header, the rows.
pub(crate) struct Section {
    pub(crate) id: &'static str,
    pub(crate) title: &'static str,
    pub(crate) header: Vec<&'static str>,
    pub(crate) rows: Vec<Vec<Cell>>,
}

/// The content of a cell.
pub(crate) enum Cell {
    Text(String),
    /// The elements of a list, one on a line (ADR-095); an empty one is `[]`,
    /// as in the CSV, so that it is not read as no value (ADR-105).
    Lines(Vec<String>),
}

/// The cells of a row without a list.
pub(crate) fn texts(cells: impl IntoIterator<Item = String>) -> Vec<Cell> {
    cells.into_iter().map(Cell::Text).collect()
}

impl Cell {
    /// The cell of a column of a row: an array of strings by its elements, any
    /// other value as the CSV's cell.
    fn of(row: &Value, column: &Column) -> Self {
        let lines = lookup(row, column)
            .and_then(Value::as_array)
            .and_then(|list| {
                list.iter()
                    .map(|one| one.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
            });
        match lines {
            Some(lines) => Self::Lines(lines),
            None => Self::Text(field(row, column)),
        }
    }

    /// The cell as HTML.
    fn html(&self) -> String {
        match self {
            Self::Text(text) => escape(text),
            Self::Lines(lines) if lines.is_empty() => "[]".to_owned(),
            Self::Lines(lines) => {
                let lines: Vec<String> = lines.iter().map(|line| escape(line)).collect();
                lines.join("<br>")
            }
        }
    }
}

/// The text as HTML: `&`, `<`, `>`, `"` and `'` become entities.
pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

/// Where a column of a table stands, the lower the further left: those of entity
/// IDs are last (ADR-121).
fn place(name: &str) -> u8 {
    match name {
        "entity_id" | "base_entity_id" | "changed_entity_id" | "group_function_id"
        | "group_macro_id" | "group_record_id" | "group_variable_id" | "candidates" => 3,
        _ => 2,
    }
}

/// The same in the table of the rows, which begins with what the row is about: the
/// file, then the name (ADR-121).
fn place_in_rows(name: &str) -> u8 {
    match name {
        "path" | "source" => 0,
        "symbol" | "name" => 1,
        _ => place(name),
    }
}

/// The columns of a table in the order they are written, as their positions: by
/// `place`, and otherwise as they are.
fn order<'a>(names: impl IntoIterator<Item = &'a str>, place: fn(&str) -> u8) -> Vec<usize> {
    let mut order: Vec<(u8, usize)> = names
        .into_iter()
        .enumerate()
        .map(|(at, name)| (place(name), at))
        .collect();
    order.sort_unstable();
    order.into_iter().map(|(_, at)| at).collect()
}

const STYLE: &str = "body{font-family:sans-serif;margin:1.5em}\
table{border-collapse:collapse;margin:1em 0}\
th,td{border:1px solid #bbb;padding:2px 6px;text-align:left;vertical-align:top}\
th{background:#eee}dt{font-weight:bold}dd{margin:0 0 .3em 1em}";

fn head(out: &mut impl Write, document: &Document) -> io::Result<()> {
    let title = escape(document.command);
    write!(
        out,
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <title>{title}</title>\n<style>{STYLE}</style>\n</head>\n<body>\n\
         <h1>{title}</h1>\n<dl id=\"summary\">\n"
    )?;
    for (label, value) in &document.summary {
        writeln!(out, "<dt>{}</dt><dd>{}</dd>", escape(label), escape(value))?;
    }
    writeln!(out, "</dl>")
}

fn header<'a>(out: &mut impl Write, names: impl IntoIterator<Item = &'a str>) -> io::Result<()> {
    out.write_all(b"<tr>")?;
    for name in names {
        write!(out, "<th>{}</th>", escape(name))?;
    }
    out.write_all(b"</tr>\n")
}

fn row<'a>(out: &mut impl Write, cells: impl IntoIterator<Item = &'a Cell>) -> io::Result<()> {
    out.write_all(b"<tr>")?;
    for cell in cells {
        write!(out, "<td>{}</td>", cell.html())?;
    }
    out.write_all(b"</tr>\n")
}

fn section(out: &mut impl Write, section: &Section) -> io::Result<()> {
    writeln!(
        out,
        "<h2>{}</h2>\n<table id=\"{}\">",
        escape(section.title),
        section.id
    )?;
    let order = order(section.header.iter().copied(), place);
    header(out, order.iter().map(|&at| section.header[at]))?;
    for cells in &section.rows {
        row(out, order.iter().map(|&at| &cells[at]))?;
    }
    writeln!(out, "</table>")
}

fn tail(out: &mut impl Write, document: &Document) -> io::Result<()> {
    out.write_all(b"</table>\n")?;
    if !document.warnings.is_empty() {
        out.write_all(b"<h2>Warnings</h2>\n<ul id=\"warnings\">\n")?;
        for (code, message) in &document.warnings {
            writeln!(
                out,
                "<li><code>{}</code> {}</li>",
                escape(code),
                escape(message)
            )?;
        }
        out.write_all(b"</ul>\n")?;
    }
    for extra in &document.sections {
        section(out, extra)?;
    }
    out.write_all(b"</body>\n</html>\n")
}

/// Write the document: the heading and the summary, the table (the header always,
/// each row as it is produced), then the warnings and the other tables. A failure to
/// read or to write ends the output with exit 40 and no envelope (ADR-015), like the
/// CSV and the JSON path.
pub(crate) fn emit(
    stdout: impl Write,
    stderr: impl Write,
    columns: &[Column],
    document: &Document,
    produce: Producer,
    exit: u8,
) -> ExitCode {
    let mut out = BufWriter::with_capacity(crate::STDOUT_BUFFER_BYTES, stdout);
    let result = (|| {
        head(&mut out, document).map_err(Stop::Visit)?;
        for table in &document.before {
            section(&mut out, table).map_err(Stop::Visit)?;
        }
        if let Some(title) = document.rows_title {
            writeln!(out, "<h2>{}</h2>", escape(title)).map_err(Stop::Visit)?;
        }
        out.write_all(b"<table id=\"rows\">\n")
            .map_err(Stop::Visit)?;
        let columns: Vec<&Column> = order(columns.iter().map(Column::name), place_in_rows)
            .into_iter()
            .map(|at| &columns[at])
            .collect();
        header(&mut out, columns.iter().map(|c| c.name())).map_err(Stop::Visit)?;
        produce(&mut |values| {
            let cells: Vec<Cell> = columns.iter().map(|c| Cell::of(values, c)).collect();
            row(&mut out, &cells)
        })?;
        tail(&mut out, document).map_err(Stop::Visit)?;
        out.flush().map_err(Stop::Visit)
    })();
    conclude(out, stderr, result, exit)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{Cell, Document, Section, emit, escape, texts};
    use crate::csv::{Column, keys};

    /// ADR-048: every string is escaped, all five characters.
    #[test]
    fn the_five_characters_are_escaped() {
        assert_eq!(
            escape("<script>alert('x' & \"y\")</script>"),
            "&lt;script&gt;alert(&#39;x&#39; &amp; &quot;y&quot;)&lt;/script&gt;"
        );
        assert_eq!(escape("plain 日本語"), "plain 日本語");
    }

    /// ADR-095, ADR-105: a list of strings is one element on a line, each
    /// escaped, and an empty one `[]`; any other value is the CSV's cell.
    #[test]
    fn a_list_of_strings_is_one_element_on_a_line() {
        let row = json!({
            "two": ["<a>", "b&c"], "none": [], "objects": [{"a": 1}], "text": "[x]", "null": null
        });
        let cells: Vec<String> = keys(&[&["two"], &["none"], &["objects"], &["text"], &["null"]])
            .iter()
            .map(|column| Cell::of(&row, column).html())
            .collect();
        assert_eq!(
            cells,
            [
                "&lt;a&gt;<br>b&amp;c",
                "[]",
                "[{&quot;a&quot;:1}]",
                "[x]",
                ""
            ]
        );
    }

    /// ADR-121: the columns of entity IDs come after the others in every table; the
    /// table of the rows begins with the file and the name, found by their exact
    /// names; otherwise each group keeps its order, the cells with their header.
    #[test]
    fn the_columns_of_a_table_are_ordered_for_a_reader() {
        let columns = keys(&[
            &["build_profile_id"],
            &["changed", "entity_id"],
            &["changed", "path"],
            &["changed", "symbol"],
            &["entity_id"],
            &["path"],
            &["symbol"],
        ]);
        let document = Document {
            command: "lcm test",
            rows_title: None,
            summary: Vec::new(),
            warnings: Vec::new(),
            before: vec![Section {
                id: "changes",
                title: "Changes",
                header: vec!["candidates", "entity", "base_entity_id", "path", "symbol"],
                rows: vec![texts(["c", "e", "b", "a.c", "f"].map(str::to_owned))],
            }],
            sections: Vec::new(),
        };
        let row = json!({
            "build_profile_id": "p",
            "changed": {"entity_id": "1", "path": "a.c", "symbol": "f"},
            "entity_id": "2",
            "path": "b.c",
            "symbol": "g",
        });
        let written = |columns: &[Column], row: &Value| {
            let mut out = Vec::new();
            emit(
                &mut out,
                Vec::new(),
                columns,
                &document,
                &mut |visit| visit(row).map_err(crate::rows::Stop::Visit),
                0,
            );
            String::from_utf8(out).unwrap()
        };
        let out = written(&columns, &row);
        for table in [
            "<tr><th>entity</th><th>path</th><th>symbol</th><th>candidates</th>\
             <th>base_entity_id</th></tr>\n\
             <tr><td>e</td><td>a.c</td><td>f</td><td>c</td><td>b</td></tr>\n",
            "<tr><th>path</th><th>symbol</th><th>build_profile_id</th><th>changed_path</th>\
             <th>changed_symbol</th><th>changed_entity_id</th><th>entity_id</th></tr>\n\
             <tr><td>b.c</td><td>g</td><td>p</td><td>a.c</td><td>f</td><td>1</td><td>2</td></tr>\n",
        ] {
            assert!(out.contains(table), "{out}");
        }
        // The file of compare and gate is `source`, the name of layout `name`.
        let columns = keys(&[&["base_path"], &["name"], &["source"]]);
        let out = written(&columns, &json!({}));
        let header = "<tr><th>source</th><th>name</th><th>base_path</th></tr>";
        assert!(out.contains(header), "{out}");
    }
}
