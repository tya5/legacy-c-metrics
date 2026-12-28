//! SARIF 2.1.0 logs (ADR-076): what an external tool found, as `lcm` takes it. One
//! `run` is one input. A result becomes an [`Item`] when it is a failure of a rule
//! (`kind` is `fail` and `level` is not `none`); the others are only counted. Only
//! what ADR-076 names is read: no `codeFlows`, `relatedLocations`, `fixes`,
//! `partialFingerprints`, `baselineState` or `taxonomies`, and only the first of
//! `locations`.

use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

/// The severity a result has (SARIF `level`; `none` is not a finding).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
    Note,
}

/// What a `startColumn` counts (SARIF `run.columnKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnKind {
    /// UTF-16 code units: the default.
    Utf16CodeUnits,
    UnicodeCodePoints,
}

/// A file path a result names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlacePath {
    /// The path of an absolute `file:` URI, or a base URI's path joined to a relative one.
    Absolute(String),
    /// A relative URI with no base: its path as written.
    Relative(String),
}

/// Where a result is: the path and the 1-based line and column as the tool counts them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub path: PlacePath,
    pub line: u32,
    pub column: u32,
}

/// A result that is a failure of a rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub rule_id: String,
    pub level: Level,
    pub message: String,
    pub place: Place,
    /// An accepted suppression of the result: its justification, if it has one.
    pub suppression: Option<Option<String>>,
}

/// One `run` of a log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// `tool.driver.name`.
    pub tool: String,
    /// `tool.driver.version`.
    pub version: String,
    pub column_kind: ColumnKind,
    /// The failures that have a place, in the order the log has them.
    pub items: Vec<Item>,
    /// The failures with no place: no location, no usable line or no path.
    pub unplaced: u64,
    /// The results that are not failures (`kind` is not `fail`, or `level` is `none`).
    pub other_kinds: u64,
}

/// A log that is not SARIF 2.1.0, or lacks what ADR-076 needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SarifError {
    pub message: String,
    /// 1-based position in the text, when the text is not JSON.
    pub position: Option<(usize, usize)>,
    /// The JSON path of the offending value, such as `runs[0].results[3]`.
    pub at: Option<String>,
}

fn bad(at: impl Into<String>, message: impl Into<String>) -> SarifError {
    SarifError {
        message: message.into(),
        position: None,
        at: Some(at.into()),
    }
}

/// The `run`s of a SARIF 2.1.0 log.
pub fn parse_sarif(text: &str) -> Result<Vec<Run>, SarifError> {
    let log: Value = serde_json::from_str(text).map_err(|err| SarifError {
        message: err.to_string(),
        position: Some((err.line(), err.column())),
        at: None,
    })?;
    match log.get("version").and_then(Value::as_str) {
        Some("2.1.0") => {}
        Some(other) => {
            return Err(bad(
                "version",
                format!("version is \"{other}\", not \"2.1.0\""),
            ));
        }
        None => return Err(bad("version", "version \"2.1.0\" is missing")),
    }
    let runs = match log.get("runs") {
        Some(Value::Array(runs)) => runs.as_slice(),
        Some(Value::Null) => &[],
        Some(_) => return Err(bad("runs", "must be an array")),
        None => return Err(bad("runs", "is missing")),
    };
    runs.iter()
        .enumerate()
        .map(|(index, run)| read_run(index, run))
        .collect()
}

fn array<'a>(value: &'a Value, key: &str, at: &str) -> Result<&'a [Value], SarifError> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(items)) => Ok(items),
        Some(_) => Err(bad(format!("{at}.{key}"), "must be an array")),
    }
}

fn string<'a>(value: &'a Value, key: &str, at: &str) -> Result<Option<&'a str>, SarifError> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(bad(format!("{at}.{key}"), "must be a string")),
    }
}

fn level_of(text: &str, at: &str) -> Result<Option<Level>, SarifError> {
    match text {
        "error" => Ok(Some(Level::Error)),
        "warning" => Ok(Some(Level::Warning)),
        "note" => Ok(Some(Level::Note)),
        "none" => Ok(None),
        other => Err(bad(at, format!("level \"{other}\" is not a SARIF level"))),
    }
}

/// What of a `run` its results need.
struct Context<'a> {
    rules: &'a [Value],
    global_messages: Option<&'a Map<String, Value>>,
    artifacts: &'a [Value],
    base_ids: Option<&'a Map<String, Value>>,
}

fn read_run(index: usize, run: &Value) -> Result<Run, SarifError> {
    let at = format!("runs[{index}]");
    let driver = run
        .get("tool")
        .and_then(|tool| tool.get("driver"))
        .ok_or_else(|| bad(format!("{at}.tool.driver"), "is missing"))?;
    let driver_at = format!("{at}.tool.driver");
    let tool = string(driver, "name", &driver_at)?
        .ok_or_else(|| bad(format!("{driver_at}.name"), "is missing"))?;
    let version = string(driver, "version", &driver_at)?.ok_or_else(|| {
        bad(
            format!("{driver_at}.version"),
            "is missing (it is the edition of the rules; lcm does not guess it)",
        )
    })?;
    let column_kind = match string(run, "columnKind", &at)? {
        None | Some("utf16CodeUnits") => ColumnKind::Utf16CodeUnits,
        Some("unicodeCodePoints") => ColumnKind::UnicodeCodePoints,
        Some(other) => {
            return Err(bad(
                format!("{at}.columnKind"),
                format!("\"{other}\" is not a SARIF columnKind"),
            ));
        }
    };
    let context = Context {
        rules: array(driver, "rules", &driver_at)?,
        global_messages: driver
            .get("globalMessageStrings")
            .and_then(Value::as_object),
        artifacts: array(run, "artifacts", &at)?,
        base_ids: run.get("originalUriBaseIds").and_then(Value::as_object),
    };
    let mut made = Run {
        tool: tool.to_owned(),
        version: version.to_owned(),
        column_kind,
        items: Vec::new(),
        unplaced: 0,
        other_kinds: 0,
    };
    for (number, result) in array(run, "results", &at)?.iter().enumerate() {
        let at = format!("{at}.results[{number}]");
        match read_result(&context, result, &at)? {
            Read::Other => made.other_kinds += 1,
            Read::Unplaced => made.unplaced += 1,
            Read::Item(item) => made.items.push(item),
        }
    }
    Ok(made)
}

enum Read {
    Item(Item),
    Unplaced,
    Other,
}

/// The rule a result points to by `rule.index`, `ruleIndex`, then by its ID.
fn descriptor<'a>(context: &Context<'a>, result: &Value, id: Option<&str>) -> Option<&'a Value> {
    let by_index = result
        .get("rule")
        .and_then(|rule| rule.get("index"))
        .or_else(|| result.get("ruleIndex"))
        .and_then(Value::as_u64)
        .and_then(|index| context.rules.get(usize::try_from(index).ok()?));
    by_index.or_else(|| {
        let id = id?;
        context
            .rules
            .iter()
            .find(|rule| rule.get("id").and_then(Value::as_str) == Some(id))
    })
}

fn read_result(context: &Context, result: &Value, at: &str) -> Result<Read, SarifError> {
    let written_id = match string(result, "ruleId", at)? {
        Some(id) => Some(id),
        None => match result.get("rule") {
            Some(rule) => string(rule, "id", &format!("{at}.rule"))?,
            None => None,
        },
    };
    let rule = descriptor(context, result, written_id);
    let rule_id = written_id
        .or_else(|| rule.and_then(|rule| rule.get("id")).and_then(Value::as_str))
        .filter(|id| !id.is_empty());
    let kind = string(result, "kind", at)?.unwrap_or("fail");
    let level = match string(result, "level", at)? {
        Some(text) => Some(text),
        None => rule
            .and_then(|rule| rule.get("defaultConfiguration"))
            .and_then(|configuration| configuration.get("level"))
            .and_then(Value::as_str),
    };
    let level = match level {
        Some(text) => level_of(text, &format!("{at}.level"))?,
        None => Some(Level::Warning),
    };
    let (true, Some(level)) = (kind == "fail", level) else {
        return Ok(Read::Other);
    };
    let rule_id = rule_id.ok_or_else(|| {
        bad(
            at,
            "the result has no rule ID (ruleId, rule.id, or a rule.index into tool.driver.rules)",
        )
    })?;
    let message = message_of(context, result, rule, at)?;
    let suppression = suppression_of(result, at)?;
    let Some(place) = place_of(context, result, at)? else {
        return Ok(Read::Unplaced);
    };
    Ok(Read::Item(Item {
        rule_id: rule_id.to_owned(),
        level,
        message,
        place,
        suppression,
    }))
}

fn message_of(
    context: &Context,
    result: &Value,
    rule: Option<&Value>,
    at: &str,
) -> Result<String, SarifError> {
    let at = format!("{at}.message");
    let message = result
        .get("message")
        .ok_or_else(|| bad(&at, "is missing"))?;
    let arguments = array(message, "arguments", &at)?;
    // A `text` is a message string too (§3.11.5): its braces are read, and its
    // placeholders are replaced when the message has `arguments`.
    if let Some(text) = string(message, "text", &at)? {
        let arguments = message.get("arguments").map(|_| arguments);
        return substitute(text, arguments, &at);
    }
    let id = string(message, "id", &at)?.ok_or_else(|| {
        bad(
            &at,
            "has neither text nor id (lcm does not make a message up)",
        )
    })?;
    let template = text_of(
        id,
        rule.and_then(|rule| rule.get("messageStrings"))
            .and_then(Value::as_object),
    )
    .or_else(|| text_of(id, context.global_messages))
    .ok_or_else(|| {
        bad(
            &at,
            format!("the message \"{id}\" is in no messageStrings of the rule or the tool"),
        )
    })?;
    substitute(template, Some(arguments), &at)
}

/// The text of the message string `id` in `strings`.
fn text_of<'a>(id: &str, strings: Option<&'a Map<String, Value>>) -> Option<&'a str> {
    strings?.get(id)?.get("text")?.as_str()
}

/// A message string, read once from the left (§3.11.5): `{{` and `}}` are a brace,
/// and `{n}` is replaced by the `n`th argument. With no `arguments` to take from,
/// `{n}` stays as written. A brace that is none of these stays too.
fn substitute(template: &str, arguments: Option<&[Value]>, at: &str) -> Result<String, SarifError> {
    let mut made = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(brace) = rest.find(['{', '}']) {
        made.push_str(&rest[..brace]);
        rest = &rest[brace..];
        if rest.starts_with("{{") || rest.starts_with("}}") {
            made.push_str(&rest[..1]);
            rest = &rest[2..];
            continue;
        }
        let number = rest
            .strip_prefix('{')
            .and_then(|after| after.split_once('}'))
            .map(|(number, _)| number)
            .filter(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()));
        match (number, arguments) {
            (Some(number), Some(arguments)) => {
                let argument = number
                    .parse::<usize>()
                    .ok()
                    .and_then(|number| arguments.get(number))
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        bad(
                            at,
                            format!("the message has a placeholder {{{number}}} with no argument"),
                        )
                    })?;
                made.push_str(argument);
                rest = &rest[number.len() + 2..];
            }
            _ => {
                made.push_str(&rest[..1]);
                rest = &rest[1..];
            }
        }
    }
    made.push_str(rest);
    Ok(made)
}

fn suppression_of(result: &Value, at: &str) -> Result<Option<Option<String>>, SarifError> {
    for (number, suppression) in array(result, "suppressions", at)?.iter().enumerate() {
        let at = format!("{at}.suppressions[{number}]");
        // The status is `accepted` when the log does not say.
        if string(suppression, "status", &at)?.is_none_or(|status| status == "accepted") {
            return Ok(Some(
                string(suppression, "justification", &at)?.map(str::to_owned),
            ));
        }
    }
    Ok(None)
}

/// A positive integer; 0 is "no value".
fn number(region: &Value, key: &str, at: &str) -> Result<Option<u32>, SarifError> {
    match region.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => match value.as_u64() {
            Some(0) => Ok(None),
            Some(number) => u32::try_from(number)
                .map(Some)
                .map_err(|_| bad(format!("{at}.{key}"), "is too large")),
            None => Err(bad(format!("{at}.{key}"), "must be a non-negative integer")),
        },
    }
}

fn place_of(context: &Context, result: &Value, at: &str) -> Result<Option<Place>, SarifError> {
    let Some(physical) = array(result, "locations", at)?
        .first()
        .and_then(|location| location.get("physicalLocation"))
    else {
        return Ok(None);
    };
    let at = format!("{at}.locations[0].physicalLocation");
    let region = physical.get("region").unwrap_or(&Value::Null);
    let Some(line) = number(region, "startLine", &format!("{at}.region"))? else {
        return Ok(None);
    };
    let column = number(region, "startColumn", &format!("{at}.region"))?.unwrap_or(1);
    let Some(artifact) = physical.get("artifactLocation") else {
        return Ok(None);
    };
    let listed = artifact
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|index| context.artifacts.get(usize::try_from(index).ok()?))
        .and_then(|artifact| artifact.get("location"));
    let field = |key: &str| {
        artifact
            .get(key)
            .and_then(Value::as_str)
            .or_else(|| listed?.get(key)?.as_str())
    };
    let Some(uri) = field("uri") else {
        return Ok(None);
    };
    Ok(
        resolve(uri, field("uriBaseId"), context.base_ids, 0).map(|path| Place {
            path,
            line,
            column,
        }),
    )
}

/// The path a URI names. A relative URI with a `uriBaseId` the log defines is joined to
/// what the base resolves to (`originalUriBaseIds`); one whose base the log does not define
/// is relative like one with no base. A URI of another scheme resolves to nothing.
fn resolve(
    uri: &str,
    base_id: Option<&str>,
    bases: Option<&Map<String, Value>>,
    depth: u32,
) -> Option<PlacePath> {
    if let Some(rest) = uri.strip_prefix("file:") {
        return file_path(rest).map(PlacePath::Absolute);
    }
    if let Some((scheme, _)) = uri.split_once(':')
        && scheme.len() > 1
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
    {
        return None;
    }
    let path = decode(uri)?;
    // A base the log does not define (`%SRCROOT%`: the reader gives it) is no base.
    let defined = base_id.filter(|id| bases.is_some_and(|bases| bases.contains_key(*id)));
    let Some(base_id) = defined else {
        return Some(if is_absolute(&path) {
            PlacePath::Absolute(path)
        } else {
            PlacePath::Relative(path)
        });
    };
    if depth >= 8 {
        return None;
    }
    let base = bases?.get(base_id)?;
    let base = resolve(
        base.get("uri")?.as_str()?,
        base.get("uriBaseId").and_then(Value::as_str),
        bases,
        depth + 1,
    )?;
    let join = |base: String| {
        if base.ends_with('/') {
            format!("{base}{path}")
        } else {
            format!("{base}/{path}")
        }
    };
    Some(match base {
        PlacePath::Absolute(base) => PlacePath::Absolute(join(base)),
        PlacePath::Relative(base) => PlacePath::Relative(join(base)),
    })
}

/// A bare path (not a URI) that is absolute: a root `/`, or a drive `C:/`.
fn is_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    path.starts_with('/')
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'/')
}

/// The path of a `file:` URI after the scheme: `///p`, `//localhost/p`, `/p`.
fn file_path(rest: &str) -> Option<String> {
    let path = match rest.strip_prefix("//") {
        Some(rest) => {
            let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
            if !host.is_empty() && host != "localhost" {
                return None;
            }
            path
        }
        None => rest,
    };
    let path = decode(path)?;
    let bytes = path.as_bytes();
    // `/C:/dir` is the drive's path.
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        return Some(path[1..].to_owned());
    }
    path.starts_with('/').then_some(path)
}

/// A URI path with its `%XX` escapes resolved; `None` if they are not UTF-8.
fn decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut made = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let digits = text.get(at + 1..at + 3)?;
            made.push(u8::from_str_radix(digits, 16).ok()?);
            at += 3;
        } else {
            made.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(made).ok()
}

/// The byte column (ADR-004, 1-based) of a SARIF `column` of `line`, counted in `kind`;
/// `None` if the line is not that long, or the column is inside a character. A line that
/// is not UTF-8 is only known at its first column.
pub fn byte_column(line: &[u8], column: u32, kind: ColumnKind) -> Option<u32> {
    let target = u64::from(column.checked_sub(1)?);
    if target == 0 {
        return Some(1);
    }
    let line = std::str::from_utf8(line).ok()?;
    let (mut units, mut bytes) = (0u64, 0u64);
    for character in line.chars() {
        if units == target {
            break;
        }
        units += match kind {
            ColumnKind::Utf16CodeUnits => character.len_utf16() as u64,
            ColumnKind::UnicodeCodePoints => 1,
        };
        bytes += character.len_utf8() as u64;
    }
    if units == target {
        u32::try_from(bytes + 1).ok()
    } else {
        None
    }
}

/// The physical lines of a file (ADR-004): separated by LF, a CR before it dropped,
/// and no empty line after a final LF.
pub struct Lines<'a> {
    text: &'a [u8],
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    pub fn new(text: &'a [u8]) -> Self {
        let mut starts = vec![0];
        starts.extend(
            text.iter()
                .enumerate()
                .filter(|&(_, &byte)| byte == b'\n')
                .map(|(at, _)| at + 1),
        );
        // What follows the last LF is a line only if it has something.
        if starts.last() == Some(&text.len()) {
            starts.pop();
        }
        Self { text, starts }
    }

    /// The `number`th line (1-based), without its line break.
    pub fn line(&self, number: u32) -> Option<&'a [u8]> {
        let at = usize::try_from(number.checked_sub(1)?).ok()?;
        let start = *self.starts.get(at)?;
        let end = match self.starts.get(at + 1) {
            Some(next) => next - 1,
            None if self.text.ends_with(b"\n") => self.text.len() - 1,
            None => self.text.len(),
        };
        let line = &self.text[start..end];
        Some(line.strip_suffix(b"\r").unwrap_or(line))
    }
}

/// Every `*.sarif` file below `directory`, in path order.
pub fn sarif_files(directory: &Path) -> io::Result<Vec<PathBuf>> {
    crate::su::files_with_extension(directory, "sarif")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(run: &str) -> String {
        format!(r#"{{"version": "2.1.0", "runs": [{run}]}}"#)
    }

    fn one_run(run: &str) -> Run {
        parse_sarif(&log(run)).expect("a valid log").remove(0)
    }

    const DRIVER: &str = r#""tool": {"driver": {"name": "cppcheck", "version": "2.13.0"}}"#;

    fn failure(run: &str) -> SarifError {
        parse_sarif(&log(run)).expect_err("an invalid log")
    }

    /// ADR-076: a failure with its rule, level, message and first location.
    #[test]
    fn a_result_is_read_with_its_rule_message_and_place() {
        let run = one_run(&format!(
            r#"{{{DRIVER}, "results": [{{
                "ruleId": "nullPointer", "level": "error",
                "message": {{"text": "Null pointer dereference: p"}},
                "locations": [{{"physicalLocation": {{
                    "artifactLocation": {{"uri": "file:///w/src/a%20b.c"}},
                    "region": {{"startLine": 12, "startColumn": 7}}}}}}]}}]}}"#
        ));
        assert_eq!(
            (run.tool.as_str(), run.version.as_str()),
            ("cppcheck", "2.13.0")
        );
        assert_eq!(run.column_kind, ColumnKind::Utf16CodeUnits);
        let item = &run.items[0];
        assert_eq!(item.rule_id, "nullPointer");
        assert_eq!(item.level, Level::Error);
        assert_eq!(item.message, "Null pointer dereference: p");
        assert_eq!(
            item.place,
            Place {
                path: PlacePath::Absolute("/w/src/a b.c".into()),
                line: 12,
                column: 7
            }
        );
        assert_eq!(item.suppression, None);
    }

    /// ADR-076: the rule is `ruleId`, `rule.id`, then the rule `rule.index` or `ruleIndex`
    /// points to; the level falls back to the rule's default, then `warning`; a message
    /// is looked up by its ID with its arguments in.
    #[test]
    fn rule_level_and_message_fall_back_in_the_order_of_the_standard() {
        let at = r#""locations": [{"physicalLocation": {"artifactLocation": {"uri": "/a.c"},
                                  "region": {"startLine": 1}}}]"#;
        let run = one_run(&format!(
            r#"{{"tool": {{"driver": {{"name": "t", "version": "1",
                "rules": [{{"id": "R1", "defaultConfiguration": {{"level": "note"}},
                           "messageStrings": {{"m": {{"text": "own {{0}} of {{1}}"}}}}}},
                          {{"id": "R2"}}],
                "globalMessageStrings": {{"g": {{"text": "global {{0}}"}}}}}}}},
              "results": [
                {{"ruleIndex": 0, "message": {{"id": "m", "arguments": ["a", "b"]}}, {at}}},
                {{"rule": {{"id": "R2"}}, "message": {{"id": "g", "arguments": ["x"]}}, {at}}},
                {{"rule": {{"index": 1}}, "level": "warning", "message": {{"text": "t"}}, {at}}}]}}"#
        ));
        let seen: Vec<_> = run
            .items
            .iter()
            .map(|item| (item.rule_id.as_str(), item.level, item.message.as_str()))
            .collect();
        assert_eq!(
            seen,
            [
                ("R1", Level::Note, "own a of b"),
                ("R2", Level::Warning, "global x"),
                ("R2", Level::Warning, "t")
            ]
        );
    }

    /// ADR-076: `{n}` is replaced in a `text` that comes with `arguments` as in a message
    /// string; with no `arguments` it stays. `{{` and `}}` are braces in both.
    #[test]
    fn placeholders_of_a_text_are_replaced_when_there_are_arguments() {
        let at = r#""locations": [{"physicalLocation": {"artifactLocation": {"uri": "/a.c"},
                                  "region": {"startLine": 1}}}]"#;
        let message = |message: &str| {
            let run = parse_sarif(&log(&format!(
                r#"{{{DRIVER}, "results": [{{"ruleId": "r", "message": {message}, {at}}}]}}"#
            )));
            run.map(|mut runs| runs.remove(0).items.remove(0).message)
        };
        assert_eq!(
            message(r#"{"text": "'{0}' of {1}", "arguments": ["a", "b"]}"#).as_deref(),
            Ok("'a' of b")
        );
        assert_eq!(
            message(r#"{"text": "braces {0} stay"}"#).as_deref(),
            Ok("braces {0} stay")
        );
        assert_eq!(
            message(r#"{"text": "{{0}} {{ }} }", "arguments": ["a"]}"#).as_deref(),
            Ok("{0} { } }")
        );
        assert_eq!(
            message(r#"{"text": "int a[] = {{ {0} }}"}"#).as_deref(),
            Ok("int a[] = { {0} }")
        );
        let missing = message(r#"{"text": "{1}", "arguments": ["a"]}"#).expect_err("no argument");
        assert_eq!(missing.at.as_deref(), Some("runs[0].results[0].message"));
    }

    /// ADR-076: a result that is not a failure is only counted, and what it does not
    /// say (rule, message) is not asked of it.
    #[test]
    fn other_kinds_and_none_level_are_counted() {
        let run = one_run(&format!(
            r#"{{{DRIVER}, "results": [
                {{"kind": "pass"}}, {{"kind": "review", "ruleId": "x"}},
                {{"level": "none", "ruleId": "y", "message": {{"text": "m"}}}}]}}"#
        ));
        assert_eq!((run.items.len(), run.other_kinds), (0, 3));
    }

    /// ADR-076: a relative URI with a `uriBaseId` is joined to the base the log gives.
    #[test]
    fn a_base_id_is_resolved_through_original_uri_base_ids() {
        let located = |base: &str, uri: &str, base_id: &str| {
            one_run(&format!(
                r#"{{{DRIVER}, {base}, "results": [{{"ruleId": "r", "message": {{"text": "m"}},
                  "locations": [{{"physicalLocation": {{
                    "artifactLocation": {{"uri": "{uri}", "uriBaseId": "{base_id}"}},
                    "region": {{"startLine": 3}}}}}}]}}]}}"#
            ))
            .items
            .first()
            .map(|item| item.place.path.clone())
        };
        let bases = r#""originalUriBaseIds": {"SRC": {"uri": "file:///w/proj/"},
                      "SUB": {"uri": "src/", "uriBaseId": "SRC"}}"#;
        assert_eq!(
            located(bases, "src/a.c", "SRC"),
            Some(PlacePath::Absolute("/w/proj/src/a.c".into()))
        );
        assert_eq!(
            located(bases, "a.c", "SUB"),
            Some(PlacePath::Absolute("/w/proj/src/a.c".into()))
        );
        // A base the log does not define is no base: the path stays relative.
        assert_eq!(
            located(bases, "a.c", "OTHER"),
            Some(PlacePath::Relative("a.c".into()))
        );
        assert_eq!(
            located(r#""x": 0"#, "a.c", "%SRCROOT%"),
            Some(PlacePath::Relative("a.c".into()))
        );
    }

    /// ADR-076: `artifactLocation.index` takes the `artifacts` entry's location; a
    /// relative URI with no base stays relative; a file URI of a drive is the drive path.
    #[test]
    fn uris_name_paths() {
        assert_eq!(
            resolve("file:///C:/proj/a.c", None, None, 0),
            Some(PlacePath::Absolute("C:/proj/a.c".into()))
        );
        assert_eq!(
            resolve("file://localhost/p/a.c", None, None, 0),
            Some(PlacePath::Absolute("/p/a.c".into()))
        );
        assert_eq!(resolve("file://host/p/a.c", None, None, 0), None);
        assert_eq!(resolve("https://x/a.c", None, None, 0), None);
        assert_eq!(
            resolve("src/a%2Bb.c", None, None, 0),
            Some(PlacePath::Relative("src/a+b.c".into()))
        );
        let run = one_run(&format!(
            r#"{{{DRIVER}, "artifacts": [{{"location": {{"uri": "x.c"}}}}, {{"location": {{"uri": "lib/y.c"}}}}],
               "results": [{{"ruleId": "r", "message": {{"text": "m"}},
                 "locations": [{{"physicalLocation": {{"artifactLocation": {{"index": 1}},
                                                       "region": {{"startLine": 2}}}}}}]}}]}}"#
        ));
        assert_eq!(
            run.items[0].place.path,
            PlacePath::Relative("lib/y.c".into())
        );
    }

    /// ADR-076: no location, no line, or an unusable path leaves a failure unplaced; the
    /// column is 1 when the region has none.
    #[test]
    fn a_result_without_a_place_is_counted_unplaced() {
        let place = |physical: &str| {
            one_run(&format!(
                r#"{{{DRIVER}, "results": [{{"ruleId": "r", "message": {{"text": "m"}},
                  "locations": [{{"physicalLocation": {physical}}}]}}]}}"#
            ))
        };
        let no_line =
            place(r#"{"artifactLocation": {"uri": "/a.c"}, "region": {"startColumn": 2}}"#);
        assert_eq!((no_line.items.len(), no_line.unplaced), (0, 1));
        let line_zero =
            place(r#"{"artifactLocation": {"uri": "/a.c"}, "region": {"startLine": 0}}"#);
        assert_eq!(line_zero.unplaced, 1);
        let no_path = place(r#"{"region": {"startLine": 4}}"#);
        assert_eq!(no_path.unplaced, 1);
        let placed = place(r#"{"artifactLocation": {"uri": "/a.c"}, "region": {"startLine": 4}}"#);
        assert_eq!(placed.items[0].place.column, 1);
        let none = one_run(&format!(
            r#"{{{DRIVER}, "results": [{{"ruleId": "r", "message": {{"text": "m"}}}}]}}"#
        ));
        assert_eq!(none.unplaced, 1);
    }

    /// ADR-076: an accepted suppression (status absent counts as accepted) is kept with
    /// its justification; one that is not accepted is not.
    #[test]
    fn only_an_accepted_suppression_counts() {
        let suppressed = |suppressions: &str| {
            one_run(&format!(
                r#"{{{DRIVER}, "results": [{{"ruleId": "r", "message": {{"text": "m"}},
                  "suppressions": {suppressions},
                  "locations": [{{"physicalLocation": {{"artifactLocation": {{"uri": "/a.c"}},
                                                        "region": {{"startLine": 1}}}}}}]}}]}}"#
            ))
            .items[0]
                .suppression
                .clone()
        };
        assert_eq!(
            suppressed(r#"[{"kind": "inSource", "justification": "reviewed"}]"#),
            Some(Some("reviewed".to_owned()))
        );
        assert_eq!(
            suppressed(r#"[{"kind": "external", "status": "accepted"}]"#),
            Some(None)
        );
        assert_eq!(
            suppressed(r#"[{"kind": "external", "status": "underReview", "justification": "j"}]"#),
            None
        );
        assert_eq!(suppressed("[]"), None);
    }

    /// ADR-076: what is not SARIF 2.1.0, or lacks the edition, the rule or the message,
    /// is an error that names where; nothing is guessed.
    #[test]
    fn a_log_that_lacks_what_lcm_needs_is_an_error() {
        let text = parse_sarif(r#"{"version": "2.1.0", "runs": [}"#).expect_err("not JSON");
        assert_eq!(text.position.map(|(line, _)| line), Some(1));
        let old = parse_sarif(r#"{"version": "2.0.0", "runs": []}"#).expect_err("old");
        assert_eq!(old.at.as_deref(), Some("version"));
        assert_eq!(
            parse_sarif(r#"{"runs": []}"#)
                .expect_err("none")
                .at
                .as_deref(),
            Some("version")
        );
        let no_version = failure(r#"{"tool": {"driver": {"name": "t"}}, "results": []}"#);
        assert_eq!(
            no_version.at.as_deref(),
            Some("runs[0].tool.driver.version")
        );
        let no_rule = failure(&format!(
            r#"{{{DRIVER}, "results": [{{"message": {{"text": "m"}}}}]}}"#
        ));
        assert_eq!(no_rule.at.as_deref(), Some("runs[0].results[0]"));
        let no_message = failure(&format!(
            r#"{{{DRIVER}, "results": [{{"ruleId": "r", "message": {{"id": "gone"}}}}]}}"#
        ));
        assert_eq!(no_message.at.as_deref(), Some("runs[0].results[0].message"));
        let bad_level = failure(&format!(
            r#"{{{DRIVER}, "results": [{{"ruleId": "r", "level": "fatal"}}]}}"#
        ));
        assert_eq!(bad_level.at.as_deref(), Some("runs[0].results[0].level"));
        let bad_column_kind = failure(&format!(
            r#"{{{DRIVER}, "columnKind": "bytes", "results": []}}"#
        ));
        assert_eq!(bad_column_kind.at.as_deref(), Some("runs[0].columnKind"));
    }

    /// ADR-076: a column counts UTF-16 code units (the default) or code points, and is
    /// turned into the byte column of the line.
    #[test]
    fn a_column_becomes_a_byte_column() {
        let line = "a日b😀c".as_bytes();
        let utf16 = |column| byte_column(line, column, ColumnKind::Utf16CodeUnits);
        let points = |column| byte_column(line, column, ColumnKind::UnicodeCodePoints);
        // a(1 byte) 日(3) b(1) 😀(4; 2 UTF-16 units) c(1): 10 bytes.
        assert_eq!(
            (utf16(1), utf16(2), utf16(3), utf16(4)),
            (Some(1), Some(2), Some(5), Some(6))
        );
        // Column 5 is inside the surrogate pair of the emoji.
        assert_eq!(
            (utf16(5), utf16(6), utf16(7), utf16(8)),
            (None, Some(10), Some(11), None)
        );
        assert_eq!(
            (points(5), points(6), points(7)),
            (Some(10), Some(11), None)
        );
        assert_eq!(utf16(0), None);
        // A line that is not UTF-8 is only known at its first column.
        assert_eq!(
            byte_column(b"\xff\xfe", 1, ColumnKind::Utf16CodeUnits),
            Some(1)
        );
        assert_eq!(
            byte_column(b"\xff\xfe", 2, ColumnKind::Utf16CodeUnits),
            None
        );
    }

    /// ADR-004: lines end at LF; a CR before it is not part of the line; a final LF makes
    /// no empty line after it.
    #[test]
    fn lines_are_the_physical_lines() {
        let lines = Lines::new(b"one\r\ntwo\n\nlast");
        let seen: Vec<_> = (1..=5).map(|n| lines.line(n)).collect();
        assert_eq!(
            seen,
            [
                Some(&b"one"[..]),
                Some(b"two"),
                Some(b""),
                Some(b"last"),
                None
            ]
        );
        let ended = Lines::new(b"x\n");
        assert_eq!((ended.line(1), ended.line(2)), (Some(&b"x"[..]), None));
        assert_eq!(Lines::new(b"").line(1), None);
        assert_eq!(ended.line(0), None);
    }
}
