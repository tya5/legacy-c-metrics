//! `.su` files (ADR-074): one line per function,
//! `path:line[:column]:function<TAB>bytes<TAB>kind`.

use std::io;
use std::path::{Path, PathBuf};

/// How the compiler bounded a function's frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackKind {
    /// A fixed frame.
    Static,
    /// A frame that grows at run time, with no bound.
    Dynamic,
    /// A frame that grows at run time, with a bound the compiler knows.
    DynamicBounded,
}

/// One line of a `.su` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// The path as the compiler wrote it (relative to its working directory, or
    /// absolute, with a drive name's `:` on Windows).
    pub path: String,
    /// The line of the function's definition (1-based).
    pub line: u32,
    pub function: String,
    pub bytes: u64,
    pub kind: StackKind,
}

/// A line that is not `path:line[:column]:function<TAB>bytes<TAB>kind`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuError {
    /// 1-based.
    pub line_number: usize,
    pub message: String,
}

/// The lines of a `.su` file. The first malformed line is an error: nothing is
/// skipped silently.
pub fn parse(text: &str) -> Result<Vec<Frame>, SuError> {
    text.lines()
        .enumerate()
        .map(|(index, line)| {
            frame(line).map_err(|message| SuError {
                line_number: index + 1,
                message,
            })
        })
        .collect()
}

fn frame(line: &str) -> Result<Frame, String> {
    let mut fields = line.split('\t');
    let (Some(location), Some(bytes), Some(kind), None) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        return Err("expected three tab-separated fields: location, bytes, kind".into());
    };
    let bytes = bytes
        .parse::<u64>()
        .map_err(|_| format!("`{bytes}` is not a number of bytes"))?;
    let kind = match kind {
        "static" => StackKind::Static,
        "dynamic" => StackKind::Dynamic,
        "dynamic,bounded" => StackKind::DynamicBounded,
        other => {
            return Err(format!(
                "`{other}` is not static, dynamic or dynamic,bounded"
            ));
        }
    };
    // From the right: the function, then the column if two numbers follow, then the
    // line; the rest is the path, which may hold a drive name's `:`.
    let (rest, function) = location.rsplit_once(':').ok_or("the location has no `:`")?;
    if function.is_empty() {
        return Err("the function name is empty".into());
    }
    let (rest, last) = rest
        .rsplit_once(':')
        .ok_or("the location has no path and line")?;
    let number = |text: &str| text.parse::<u32>().ok().filter(|&number| number > 0);
    let (path, line) = match (number(last), rest.rsplit_once(':')) {
        // `path:line:column:function`.
        (Some(_), Some((path, line))) if number(line).is_some() => {
            (path, number(line).expect("checked"))
        }
        // `path:line:function`.
        (Some(line), _) => (rest, line),
        (None, _) => return Err(format!("`{last}` is not a line number")),
    };
    if path.is_empty() {
        return Err("the path is empty".into());
    }
    Ok(Frame {
        path: path.to_owned(),
        line,
        function: function.to_owned(),
        bytes,
        kind,
    })
}

/// What the lines of one function in one build profile say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackReading {
    /// Every line gives this many bytes (`static` or `dynamic,bounded`).
    Bytes(u64),
    /// Every line is `dynamic`: no bound.
    Unbounded,
    /// The lines differ (the function was read in several translation units).
    Differ,
}

/// The reading of a function's lines, which are not empty: they must all say the
/// same thing for it to be one.
pub fn reading(frames: &[&Frame]) -> StackReading {
    let one = |frame: &Frame| match frame.kind {
        StackKind::Dynamic => StackReading::Unbounded,
        StackKind::Static | StackKind::DynamicBounded => StackReading::Bytes(frame.bytes),
    };
    let first = one(frames.first().expect("a function with lines has one"));
    if frames.iter().all(|frame| one(frame) == first) {
        first
    } else {
        StackReading::Differ
    }
}

/// Which of the functions of one name a line is about: the only one, or the only
/// one whose head (its first line to the line of its body's `{`) holds the line.
/// `heads` are the functions' (first line, line of `{`).
pub fn pick_function(heads: &[(u32, u32)], line: u32) -> Option<usize> {
    if let [_] = heads {
        return Some(0);
    }
    let mut holding = heads
        .iter()
        .enumerate()
        .filter(|(_, (first, open))| (*first..=*open).contains(&line))
        .map(|(index, _)| index);
    match (holding.next(), holding.next()) {
        (Some(only), None) => Some(only),
        _ => None,
    }
}

/// Every `*.su` file below `directory`, in path order.
pub fn su_files(directory: &Path) -> io::Result<Vec<PathBuf>> {
    files_with_extension(directory, "su")
}

/// Every file below `directory` whose extension is `extension`, in path order.
pub(crate) fn files_with_extension(directory: &Path, extension: &str) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory)? {
            let path = entry?.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|actual| actual == extension) {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(line: &str) -> Frame {
        parse(line).expect("a valid line").remove(0)
    }

    /// ADR-074: the line is read from the right, so a drive name's `:` stays in the
    /// path; the column is optional.
    #[test]
    fn a_line_is_read_from_the_right() {
        let frame = one("src/a.c:12:5:main\t48\tstatic");
        assert_eq!(
            (frame.path.as_str(), frame.line, frame.function.as_str()),
            ("src/a.c", 12, "main")
        );
        assert_eq!((frame.bytes, frame.kind), (48, StackKind::Static));
        let frame = one("src/a.c:12:main\t16\tdynamic,bounded");
        assert_eq!((frame.path.as_str(), frame.line), ("src/a.c", 12));
        assert_eq!(frame.kind, StackKind::DynamicBounded);
        let frame = one("C:/proj/a.c:7:3:f\t8\tdynamic");
        assert_eq!((frame.path.as_str(), frame.line), ("C:/proj/a.c", 7));
        assert_eq!(frame.kind, StackKind::Dynamic);
        // Without a column, a drive name still stays in the path.
        let frame = one("C:\\proj\\a.c:7:f\t8\tstatic");
        assert_eq!((frame.path.as_str(), frame.line), ("C:\\proj\\a.c", 7));
    }

    /// ADR-074: a line of another shape is an error with its number, never skipped.
    #[test]
    fn a_malformed_line_is_an_error_with_its_line_number() {
        for (text, number) in [
            ("a.c:1:f\t4\tstatic\nnot a line\n", 2),
            ("a.c:1:f\t4\n", 1),
            ("a.c:1:f\t4\tstatic\textra\n", 1),
            ("a.c:1:f\tfour\tstatic\n", 1),
            ("a.c:1:f\t4\tfixed\n", 1),
            ("a.c:x:f\t4\tstatic\n", 1),
            ("a.c:0:f\t4\tstatic\n", 1),
            ("a.c:1:\t4\tstatic\n", 1),
            (":1:f\t4\tstatic\n", 1),
            ("a.c:1:f\t4\tstatic\n\na.c:2:g\t4\tstatic\n", 2),
        ] {
            let error = parse(text).expect_err(text);
            assert_eq!(error.line_number, number, "{text:?}: {error:?}");
        }
    }

    #[test]
    fn lines_that_differ_do_not_make_one_reading() {
        let f = |text: &str| one(text);
        let (a, b, c) = (
            f("h.h:1:f\t16\tstatic"),
            f("h.h:1:f\t16\tdynamic,bounded"),
            f("h.h:1:f\t24\tstatic"),
        );
        assert_eq!(reading(&[&a, &b]), StackReading::Bytes(16));
        assert_eq!(reading(&[&a, &c]), StackReading::Differ);
        let d = f("h.h:1:f\t16\tdynamic");
        assert_eq!(reading(&[&d, &d]), StackReading::Unbounded);
        assert_eq!(reading(&[&a, &d]), StackReading::Differ);
    }

    /// ADR-074: one function of the name is the match; several are told apart by the
    /// head's lines; no decision is a non-match.
    #[test]
    fn functions_of_one_name_are_told_apart_by_their_heads() {
        assert_eq!(pick_function(&[(10, 12)], 99), Some(0));
        let heads = [(10, 11), (30, 32)];
        assert_eq!(pick_function(&heads, 10), Some(0));
        assert_eq!(pick_function(&heads, 32), Some(1));
        assert_eq!(pick_function(&heads, 20), None);
        assert_eq!(pick_function(&[(10, 20), (15, 25)], 17), None);
    }
}
