//! HTML output (ADR-048): the table of the CSV (ADR-038) in one self-contained HTML5
//! document. The columns, their order, the rows and the cell strings are the CSV's
//! own (`csv::Column`, `csv::field`); only the writer differs. No script, no external
//! resource, no link, no generation time: the same input gives the same bytes.

use std::io::{self, BufWriter, Write};
use std::process::ExitCode;

use crate::csv::{Column, Producer, conclude, field};
use crate::rows::Stop;

/// What surrounds the table of one command.
pub(crate) struct Document {
    /// The command as the user typed it, for the heading: `lcm report`.
    pub(crate) command: &'static str,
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
    pub(crate) rows: Vec<Vec<String>>,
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

fn row(
    out: &mut impl Write,
    tag: &str,
    cells: impl IntoIterator<Item = impl AsRef<str>>,
) -> io::Result<()> {
    out.write_all(b"<tr>")?;
    for cell in cells {
        write!(out, "<{tag}>{}</{tag}>", escape(cell.as_ref()))?;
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
    row(out, "th", &section.header)?;
    for cells in &section.rows {
        row(out, "td", cells)?;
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
        out.write_all(b"<table id=\"rows\">\n")
            .map_err(Stop::Visit)?;
        row(&mut out, "th", columns.iter().map(Column::name)).map_err(Stop::Visit)?;
        produce(&mut |values| {
            let cells: Vec<String> = columns.iter().map(|c| field(values, c)).collect();
            row(&mut out, "td", &cells)
        })?;
        tail(&mut out, document).map_err(Stop::Visit)?;
        out.flush().map_err(Stop::Visit)
    })();
    conclude(out, stderr, result, exit)
}

#[cfg(test)]
mod tests {
    use super::escape;

    /// ADR-048: every string is escaped, all five characters.
    #[test]
    fn the_five_characters_are_escaped() {
        assert_eq!(
            escape("<script>alert('x' & \"y\")</script>"),
            "&lt;script&gt;alert(&#39;x&#39; &amp; &quot;y&quot;)&lt;/script&gt;"
        );
        assert_eq!(escape("plain 日本語"), "plain 日本語");
    }
}
