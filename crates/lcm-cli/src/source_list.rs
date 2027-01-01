//! Bounded input and path preflight for the opt-in source-only list. Results
//! are still collected by the existing analyzer, not streamed or bounded here.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::config::Excluder;

#[derive(Clone, Copy)]
struct Limits {
    document: usize,
    record: usize,
    entries: usize,
    paths: usize,
}

const LIMITS: Limits = Limits {
    document: 64 * 1024 * 1024,
    record: 16 * 1024,
    entries: 100_000,
    paths: 128 * 1024 * 1024,
};

#[derive(Debug)]
pub(crate) struct Job {
    pub(crate) path: PathBuf,
    pub(crate) display: Rc<str>,
}

#[derive(Debug)]
pub(crate) struct InputError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) line: Option<usize>,
    pub(crate) first_line: Option<usize>,
}

impl InputError {
    fn new(code: &'static str, line: Option<usize>, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            line,
            first_line: None,
        }
    }

    fn invalid(line: Option<usize>, message: impl Into<String>) -> Self {
        Self::new("invalid_source_list", line, message)
    }

    fn io(line: Option<usize>, path: &Path, error: io::Error) -> Self {
        Self::new(
            "source_list_io",
            line,
            format!("{}: {error}", path.display()),
        )
    }

    fn limit(line: usize, kind: &str, max: usize) -> Self {
        Self::new(
            "source_list_limit",
            Some(line),
            format!("source list {kind} limit exceeded ({max})"),
        )
    }

    fn duplicate(line: usize, first_line: usize, kind: &str) -> Self {
        let mut error = Self::new(
            "duplicate_source_list_path",
            Some(line),
            format!("line {line} repeats the {kind} path from line {first_line}"),
        );
        error.first_line = Some(first_line);
        error
    }
}

pub(crate) fn prepare(
    root: Option<&Path>,
    list: &Path,
    excluder: &mut Excluder,
) -> Result<Vec<Job>, InputError> {
    let root = match root {
        Some(root) => root.to_owned(),
        None => std::env::current_dir().map_err(|err| {
            InputError::new(
                "source_list_io",
                None,
                format!("cannot read the current directory: {err}"),
            )
        })?,
    };
    let root = root
        .canonicalize()
        .map_err(|err| InputError::io(None, &root, err))?;
    if !fs::metadata(&root)
        .map_err(|err| InputError::io(None, &root, err))?
        .is_dir()
    {
        return Err(InputError::invalid(
            None,
            "source list root is not a directory",
        ));
    }

    // Check before open to avoid opening a FIFO in a stable tree. The opened
    // handle is checked too; this is not protection against concurrent swaps.
    let require_file = |metadata: io::Result<fs::Metadata>| {
        if !metadata
            .map_err(|err| InputError::io(None, list, err))?
            .is_file()
        {
            return Err(InputError::invalid(
                None,
                "source list is not a regular file",
            ));
        }
        Ok(())
    };
    require_file(fs::metadata(list))?;
    let file = File::open(list).map_err(|err| InputError::io(None, list, err))?;
    require_file(file.metadata())?;
    prepare_reader(&root, list, BufReader::new(file), LIMITS, excluder)
}

fn prepare_reader(
    root: &Path,
    list: &Path,
    mut reader: impl BufRead,
    limits: Limits,
    excluder: &mut Excluder,
) -> Result<Vec<Job>, InputError> {
    let mut jobs = Vec::new();
    let mut logical_paths = BTreeMap::<String, usize>::new();
    let mut canonical_keys = BTreeMap::<Rc<str>, usize>::new();
    let mut paths_left = limits.paths;
    read_records(&mut reader, list, limits, |line, name| {
        let logical = logical_path(name).ok_or_else(|| {
            let problem = name_problem(name);
            InputError::invalid(
                Some(line),
                format!(
                    "source list line {line}: `{name}` {problem}; \
                     entries are paths relative to the --root directory"
                ),
            )
        })?;
        // The configuration's `exclude` is judged on the logical name, before the
        // file is looked at (ADR-023).
        if excluder.excludes(&logical) {
            return Ok(());
        }
        if let Some(first) = logical_paths.get(&logical) {
            return Err(InputError::duplicate(line, *first, "logical"));
        }

        let path = root.join(&logical);
        let canonical = path
            .canonicalize()
            .map_err(|err| InputError::io(Some(line), &path, err))?;
        let relative = canonical.strip_prefix(root).map_err(|_| {
            InputError::invalid(Some(line), "source list file resolves outside the root")
        })?;
        if !fs::metadata(&canonical)
            .map_err(|err| InputError::io(Some(line), &canonical, err))?
            .is_file()
        {
            return Err(InputError::invalid(
                Some(line),
                "source list entry is not a regular file",
            ));
        }
        let display = relative
            .components()
            .map(|part| part.as_os_str().to_str())
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| {
                InputError::invalid(Some(line), "source list display path is not UTF-8")
            })?
            .join("/");
        // The v2 bridge serializes the full path as UTF-8. A valid relative
        // display name does not prove that the resolved root is representable.
        if canonical.to_str().is_none() {
            return Err(InputError::invalid(
                Some(line),
                "source list canonical absolute path is not UTF-8",
            ));
        }
        if let Some(first) = canonical_keys.get(display.as_str()) {
            return Err(InputError::duplicate(line, *first, "canonical"));
        }
        // Each string is charged once: the display key is shared with the
        // canonical duplicate index. Counts exclude container overhead.
        for len in [
            logical.len(),
            canonical.as_os_str().as_encoded_bytes().len(),
            display.len(),
        ] {
            paths_left = paths_left
                .checked_sub(len)
                .ok_or_else(|| InputError::limit(line, "retained path bytes", limits.paths))?;
        }
        let display: Rc<str> = display.into();
        logical_paths.insert(logical, line);
        canonical_keys.insert(Rc::clone(&display), line);
        jobs.push(Job {
            path: canonical,
            display,
        });
        Ok(())
    })?;
    Ok(jobs)
}

fn read_records(
    reader: &mut impl BufRead,
    list: &Path,
    limits: Limits,
    mut visit: impl FnMut(usize, &str) -> Result<(), InputError>,
) -> Result<(), InputError> {
    let mut document_left = limits.document;
    let mut line = 1;
    let mut record = Vec::new();
    loop {
        let buf = reader
            .fill_buf()
            .map_err(|err| InputError::io(Some(line), list, err))?;
        let eof = buf.is_empty();
        let (take, ends_line) = match buf.iter().position(|&byte| byte == b'\n') {
            Some(index) => (index + 1, true),
            None => (buf.len(), false),
        };
        if take > document_left {
            return Err(InputError::limit(line, "document bytes", limits.document));
        }
        if take > limits.record - record.len() {
            return Err(InputError::limit(line, "record bytes", limits.record));
        }
        if take != 0 {
            record.extend_from_slice(&buf[..take]);
            document_left -= take;
            reader.consume(take);
        }
        if ends_line || (eof && !record.is_empty()) {
            if line > limits.entries {
                return Err(InputError::limit(line, "entries", limits.entries));
            }
            let name = if ends_line {
                let without_lf = &record[..record.len() - 1];
                without_lf.strip_suffix(b"\r").unwrap_or(without_lf)
            } else {
                &record
            };
            let name = std::str::from_utf8(name)
                .map_err(|_| InputError::invalid(Some(line), "source list record is not UTF-8"))?;
            if line == 1 && name.starts_with('\u{feff}') {
                return Err(InputError::invalid(
                    Some(line),
                    "source list must not have a BOM",
                ));
            }
            visit(line, name)?;
            line += 1;
            record.clear();
        }
        if eof {
            break;
        }
    }
    if line == 1 {
        return Err(InputError::invalid(None, "source list is empty"));
    }
    Ok(())
}

fn logical_path(name: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in name.split('/') {
        if part == "." {
            continue;
        }
        if part.is_empty()
            || part.ends_with('.')
            || part.ends_with(char::is_whitespace)
            || part
                .chars()
                .any(|c| c.is_control() || "<>:\"\\|?*".contains(c))
            || reserved_name(part)
        {
            return None;
        }
        parts.push(part);
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// What to call a name that `logical_path` refused.
fn name_problem(name: &str) -> &'static str {
    // Judged on the text, so a list reads the same on every host.
    let drive_absolute =
        matches!(name.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic());
    if name.is_empty() {
        "is empty"
    } else if name.starts_with(['/', '\\']) || drive_absolute {
        "is an absolute path"
    } else if name.split('/').any(|part| part == "..") {
        "has a `..` part"
    } else {
        "is not a valid relative name"
    }
}

fn reserved_name(part: &str) -> bool {
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(char::is_whitespace);
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || upper
        .strip_prefix("COM")
        .or_else(|| upper.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

#[cfg(test)]
#[path = "source_list_tests.rs"]
mod tests;
