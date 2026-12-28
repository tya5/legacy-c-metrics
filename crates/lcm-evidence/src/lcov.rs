//! LCOV tracefiles (ADR-077): the `DA` and `BRDA` records of the sections
//! (`SF:` to `end_of_record`) of a `*.info` file. The record forms are those of the
//! `geninfo` manual, "TRACEFILE FORMAT".

use std::io;
use std::path::{Path, PathBuf};

/// The keys of the format whose content is not read, wherever they are.
const UNUSED_KEYS: [&str; 19] = [
    "TN", "VER", "LH", "LF", "BRF", "BRH", "FN", "FNDA", "FNF", "FNH", "FNL", "FNA", "FNM", "FNC",
    "FNCF", "FNCH", "MCDC", "MCF", "MCH",
];

/// The records of one section: one source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// The path as written (without the file index of `SF:`).
    pub path: String,
    /// In the section's order.
    pub records: Vec<Record>,
}

/// A `DA` or `BRDA` record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// 1-based.
    pub line: u32,
    /// `None` for a `DA`.
    pub branch: Option<Branch>,
    /// The line was executed, or the branch was taken, at least once.
    pub hit: bool,
}

/// What tells one branch of a line from another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    pub block: u32,
    /// `^<location>`: the line the block is written from, when it is not the record's.
    pub location: Option<u32>,
    /// A number, or an expression that may hold commas.
    pub name: String,
    /// `U`: not to be counted.
    pub unreachable: bool,
}

/// A line that is not part of the format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LcovError {
    /// 1-based.
    pub line_number: usize,
    pub message: String,
}

/// The `*.info` files below `directory`, sorted.
pub fn info_files(directory: &Path) -> io::Result<Vec<PathBuf>> {
    crate::su::files_with_extension(directory, "info")
}

/// The sections of a tracefile. The first line that is not of the format is an
/// error: nothing of the records is skipped silently.
pub fn parse_lcov(text: &str) -> Result<Vec<Section>, LcovError> {
    let mut sections = Vec::new();
    // The open section and the number of its `SF` line.
    let mut open: Option<(Section, usize)> = None;
    for (index, line) in text.lines().enumerate() {
        let line_number = index + 1;
        let error = |message: String| LcovError {
            line_number,
            message,
        };
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "end_of_record" {
            let (section, _) = open
                .take()
                .ok_or_else(|| error("end_of_record with no SF before it".into()))?;
            sections.push(section);
            continue;
        }
        let (key, value) = line
            .split_once(':')
            .ok_or_else(|| error(format!("`{line}` is not a record")))?;
        match key {
            "SF" | "KF" => {
                if open.is_some() {
                    return Err(error("SF before the end_of_record of a section".into()));
                }
                let path = without_index(value);
                if path.is_empty() {
                    return Err(error("the path is empty".into()));
                }
                open = Some((
                    Section {
                        path: path.to_owned(),
                        records: Vec::new(),
                    },
                    line_number,
                ));
            }
            "DA" | "BRDA" => {
                let (section, _) = open
                    .as_mut()
                    .ok_or_else(|| error(format!("{key} outside a section")))?;
                let record = if key == "DA" { da(value) } else { brda(value) };
                section.records.push(record.map_err(error)?);
            }
            key if UNUSED_KEYS.contains(&key) => {}
            other => return Err(error(format!("`{other}` is not a key of the format"))),
        }
    }
    match open {
        None => Ok(sections),
        Some((_, line_number)) => Err(LcovError {
            line_number,
            message: "the section has no end_of_record".into(),
        }),
    }
}

/// `[<index>,]<path>`: a path that begins with digits and a comma has an index.
fn without_index(value: &str) -> &str {
    match value.split_once(',') {
        Some((index, path)) if digits(index) => path,
        _ => value,
    }
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn number<T: std::str::FromStr>(text: &str, what: &str) -> Result<T, String> {
    digits(text)
        .then(|| text.parse().ok())
        .flatten()
        .ok_or_else(|| format!("`{text}` is not {what}"))
}

fn line_of(text: &str) -> Result<u32, String> {
    match number(text, "a line number")? {
        0 => Err("line 0 is not a line number".into()),
        line => Ok(line),
    }
}

/// `<line>,<count>[,[<checksum>][,<end>]]`.
fn da(value: &str) -> Result<Record, String> {
    let fields: Vec<&str> = value.split(',').collect();
    let (line, count) = match fields[..] {
        [line, count] | [line, count, _] => (line, count),
        [line, count, _, end] => {
            line_of(end)?;
            (line, count)
        }
        _ => return Err("expected DA:<line>,<count>[,[<checksum>][,<end>]]".into()),
    };
    Ok(Record {
        line: line_of(line)?,
        branch: None,
        hit: number::<u64>(count, "an execution count")? > 0,
    })
}

/// `<line>,[e][f][U]<block>[^<location>],<branch>,<taken>`.
fn brda(value: &str) -> Result<Record, String> {
    const FORM: &str = "expected BRDA:<line>,<block>,<branch>,<taken>";
    let (line, rest) = value.split_once(',').ok_or(FORM)?;
    let (block, rest) = rest.split_once(',').ok_or(FORM)?;
    let (name, taken) = rest.rsplit_once(',').ok_or(FORM)?;
    let block = block.strip_prefix('e').unwrap_or(block);
    let block = block.strip_prefix('f').unwrap_or(block);
    let (block, unreachable) = match block.strip_prefix('U') {
        Some(block) => (block, true),
        None => (block, false),
    };
    let (block, location) = match block.split_once('^') {
        Some((block, location)) => (block, Some(line_of(location)?)),
        None => (block, None),
    };
    if name.is_empty() {
        return Err("the branch is empty".into());
    }
    let hit = taken != "-" && number::<u64>(taken, "a count of the branch or `-`")? > 0;
    Ok(Record {
        line: line_of(line)?,
        branch: Some(Branch {
            block: number(block, "a block number")?,
            location,
            name: name.to_owned(),
            unreachable,
        }),
        hit,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn records(body: &str) -> Vec<Record> {
        parse_lcov(&format!("SF:a.c\n{body}\nend_of_record\n"))
            .expect("a valid tracefile")
            .remove(0)
            .records
    }

    fn branch(line: &str) -> (u32, Branch, bool) {
        let record = records(line).remove(0);
        (record.line, record.branch.expect("a BRDA"), record.hit)
    }

    /// ADR-077 (geninfo "TRACEFILE FORMAT"): the checksum and the end of a `DA` are
    /// accepted and not used.
    #[test]
    fn a_da_is_its_line_and_whether_it_ran() {
        let read: Vec<(u32, bool)> = records("DA:1,0\nDA:2,3,abc\nDA:3,1,,5\nDA:4,0,x,9")
            .iter()
            .map(|record| (record.line, record.hit))
            .collect();
        assert_eq!(read, [(1, false), (2, true), (3, true), (4, false)]);
    }

    /// ADR-077: the marks of a block, its location, and a branch that is an
    /// expression with commas. `-` is not taken.
    #[test]
    fn a_brda_has_marks_a_location_and_a_branch_of_any_text() {
        let (line, read, hit) = branch("BRDA:7,efU2^9,f(a, b) == 1,-");
        assert_eq!(
            (line, read, hit),
            (
                7,
                Branch {
                    block: 2,
                    location: Some(9),
                    name: "f(a, b) == 1".into(),
                    unreachable: true,
                },
                false
            )
        );
        let (_, read, hit) = branch("BRDA:7,e0,1,4");
        assert_eq!(
            (read.name.as_str(), read.unreachable, hit),
            ("1", false, true)
        );
    }

    /// ADR-077: the index of `SF:`, comments, blank lines and the unused keys,
    /// inside and outside a section.
    #[test]
    fn unused_keys_are_not_read_wherever_they_are() {
        let sections = parse_lcov(
            "# made by a test\nTN:one\nLF:9\n\nSF:3,12,odd.c\nTN:two\nVER:x\nFNDA:1,f\nDA:1,1\n\
             MCDC:1,2,f,0,0,x\nend_of_record\nBRH:0\nKF:b.c\nend_of_record\n",
        )
        .expect("a valid tracefile");
        let paths: Vec<(&str, usize)> = sections
            .iter()
            .map(|section| (section.path.as_str(), section.records.len()))
            .collect();
        assert_eq!(paths, [("12,odd.c", 1), ("b.c", 0)]);
    }

    /// ADR-077: what is not of the format is an error at its line.
    #[test]
    fn a_line_not_of_the_format_is_an_error_at_its_line() {
        for (text, line) in [
            ("DA:1,1\n", 1),
            ("BRDA:1,0,0,1\n", 1),
            ("end_of_record\n", 1),
            ("SF:a.c\nSF:b.c\n", 2),
            ("TN:\nSF:a.c\nDA:1,1\n", 2),
            ("XX:1\n", 1),
            ("hello\n", 1),
            ("SF:\n", 1),
            ("SF:a.c\nDA:0,1\nend_of_record\n", 2),
            ("SF:a.c\nDA:1\nend_of_record\n", 2),
            ("SF:a.c\nDA:1,-1\nend_of_record\n", 2),
            ("SF:a.c\nDA:1,1,x,y\nend_of_record\n", 2),
            ("SF:a.c\nBRDA:1,0,1\nend_of_record\n", 2),
            ("SF:a.c\nBRDA:1,x,0,1\nend_of_record\n", 2),
            ("SF:a.c\nBRDA:1,0,0,many\nend_of_record\n", 2),
        ] {
            let error = parse_lcov(text).expect_err(text);
            assert_eq!(error.line_number, line, "{text:?}: {}", error.message);
        }
    }
}
