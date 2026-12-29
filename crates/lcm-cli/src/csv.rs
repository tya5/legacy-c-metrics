//! CSV output (ADR-038): RFC 4180, the rows of `lcm report`, `lcm compare` and
//! `lcm gate` as the JSON path produces them, written one at a time. Only the
//! writer differs from the JSON path; the rows, their order and their values are
//! the producers' own.

use std::io::{self, BufWriter, Write};
use std::process::ExitCode;

use serde_json::Value;

use crate::failure::EXIT_OUTPUT;
use crate::rows::Stop;

/// `--format json|csv|html` of `lcm report` and `lcm compare`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum TableFormat {
    Json,
    Csv,
    Html,
}

/// One step into a row.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Key(String),
    Index(usize),
    /// The element of an array whose `key` is `equals`.
    Element {
        key: &'static str,
        equals: String,
    },
}

/// A column: its name and where its field is in the row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Column {
    name: String,
    path: Vec<Step>,
}

impl Column {
    pub(crate) fn name(&self) -> &str {
        &self.name
    }
}

/// The columns of the keys, nested objects joined by `_` (`group_function_id` is
/// `group.function.id`). Each entry is a path of keys.
pub(crate) fn keys(paths: &[&[&str]]) -> Vec<Column> {
    paths
        .iter()
        .map(|path| Column {
            name: path.join("_"),
            path: path
                .iter()
                .map(|key| Step::Key((*key).to_owned()))
                .collect(),
        })
        .collect()
}

/// The four columns of a source range `{start: [line, column], end: [line, column]}`
/// (`source_range_start_line`, `_start_column`, `_end_line`, `_end_column`).
pub(crate) fn range(prefix: &str) -> Vec<Column> {
    let mut columns = Vec::new();
    for edge in ["start", "end"] {
        for (index, part) in ["line", "column"].into_iter().enumerate() {
            columns.push(Column {
                name: format!("{prefix}_{edge}_{part}"),
                path: vec![
                    Step::Key(prefix.to_owned()),
                    Step::Key(edge.to_owned()),
                    Step::Index(index),
                ],
            });
        }
    }
    columns
}

/// The columns of the entry of a statistic in the array `prefix`
/// (`worst_profile_sum_value`, ...), in the order of `parts`.
pub(crate) fn per_stat(prefix: &str, stat: &str, parts: &[&str]) -> Vec<Column> {
    parts
        .iter()
        .map(|part| Column {
            name: format!("{prefix}_{stat}_{part}"),
            path: vec![
                Step::Key(prefix.to_owned()),
                Step::Element {
                    key: "stat",
                    equals: stat.to_owned(),
                },
                Step::Key((*part).to_owned()),
            ],
        })
        .collect()
}

/// The field of a row: nothing for null or a missing key; a number as the JSON
/// text; a string as it is; `true` or `false`; an array (or object) as its JSON text.
pub(crate) fn field(row: &Value, column: &Column) -> String {
    match lookup(row, column) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    }
}

/// The value of a row the column is of, where the row has it.
pub(crate) fn lookup<'a>(row: &'a Value, column: &Column) -> Option<&'a Value> {
    let mut value = row;
    for step in &column.path {
        let next = match step {
            Step::Key(key) => value.get(key),
            Step::Index(index) => value.get(index),
            Step::Element { key, equals } => value
                .as_array()
                .and_then(|items| items.iter().find(|item| item[*key] == *equals)),
        };
        value = next?;
    }
    Some(value)
}

/// One record: the fields joined by commas, quoted where RFC 4180 needs it, and
/// ended by CRLF.
fn write_record<'a>(
    out: &mut impl Write,
    fields: impl IntoIterator<Item = &'a str>,
) -> io::Result<()> {
    let mut first = true;
    for field in fields {
        if !first {
            out.write_all(b",")?;
        }
        first = false;
        if field.contains([',', '"', '\r', '\n']) {
            out.write_all(b"\"")?;
            out.write_all(field.replace('"', "\"\"").as_bytes())?;
            out.write_all(b"\"")?;
        } else {
            out.write_all(field.as_bytes())?;
        }
    }
    out.write_all(b"\r\n")
}

/// The producer of the rows: calls its argument with each row, in order, or says
/// why it stopped.
pub(crate) type Producer<'a> =
    &'a mut dyn FnMut(&mut dyn FnMut(&Value) -> io::Result<()>) -> Result<(), Stop<io::Error>>;

/// Write the table: the header always, then each row; the warnings go to stderr.
/// A failure to read or to write ends the output with exit 40 and no envelope
/// (ADR-015), like the JSON path.
pub(crate) fn emit(
    stdout: impl Write,
    mut stderr: impl Write,
    columns: &[Column],
    warnings: &[String],
    produce: Producer,
    exit: u8,
) -> ExitCode {
    for warning in warnings {
        // Nothing can be told if stderr is closed.
        let _ = writeln!(stderr, "lcm: warning: {warning}");
    }
    let mut out = BufWriter::with_capacity(crate::STDOUT_BUFFER_BYTES, stdout);
    let result = (|| {
        write_record(&mut out, columns.iter().map(Column::name)).map_err(Stop::Visit)?;
        produce(&mut |row| {
            let fields: Vec<String> = columns.iter().map(|c| field(row, c)).collect();
            write_record(&mut out, fields.iter().map(String::as_str))
        })?;
        out.flush().map_err(Stop::Visit)
    })();
    conclude(out, stderr, result, exit)
}

/// End a streamed table (CSV or HTML): discard our own pending bytes without a drop
/// flush, as `emit_envelope` does, and turn a failure into exit 40 with one line on
/// stderr and no envelope.
pub(crate) fn conclude(
    out: BufWriter<impl Write>,
    mut stderr: impl Write,
    result: Result<(), Stop<io::Error>>,
    exit: u8,
) -> ExitCode {
    let _ = out.into_parts();
    match result {
        Ok(()) => ExitCode::from(exit),
        Err(stop) => {
            let message = match stop {
                Stop::Read(message) => format!("cannot read the snapshot: {message}"),
                Stop::Visit(err) => format!("failed to write output: {err}"),
            };
            let _ = writeln!(stderr, "lcm: {message}");
            ExitCode::from(EXIT_OUTPUT)
        }
    }
}

#[cfg(test)]
#[path = "csv_tests.rs"]
mod tests;
