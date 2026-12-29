//! `--compile-commands` / `--system-include` input (ADR-016 §入力). A
//! compilation database selects the files and names one build profile each.
//! Nothing here starts a compiler or reads a source file.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use lcm_core::ProfileSnapshot;
use serde::Deserialize;
use serde::de::{self, Deserializer, MapAccess, Visitor};
use serde_json::value::RawValue;
use serde_json::{Value, json};

use crate::failure::Failure;

/// The resolved `--compile-commands` and `--system-include` input. Without
/// either option it is empty.
#[derive(Debug, Default)]
pub(crate) struct Input {
    /// One per database, in command-line order.
    pub(crate) profiles: Vec<Profile>,
    /// The union of all databases' files, once each, in first-seen order.
    pub(crate) files: Vec<PathBuf>,
    /// `--profile-stats`: also output the cross-profile statistics.
    pub(crate) profile_stats: bool,
    /// The configuration's `exclude`: files left out of the analysis (ADR-023).
    pub(crate) exclude: Vec<crate::config::Glob>,
    /// The configuration's `[embedded]` lists (ADR-067).
    pub(crate) embedded: crate::config::Embedded,
    /// The configuration's `[rules]` (ADR-069).
    pub(crate) rules: crate::config::Rules,
}

/// One build profile: a database's entries by file.
#[derive(Debug)]
pub(crate) struct Profile {
    pub(crate) id: String,
    /// The database path as the user gave it, with POSIX separators.
    compile_commands: String,
    entry_count: u64,
    entries: BTreeMap<PathBuf, Entry>,
    /// Absolute, existing `--system-include` directories for this profile:
    /// the unnamed ones and the ones naming it, in command-line order.
    pub(crate) system_includes: Vec<PathBuf>,
    /// Absolute, existing `--stack-usage` directories for this profile, in
    /// command-line order (ADR-074).
    pub(crate) stack_usage: Vec<PathBuf>,
    /// Absolute, existing `--coverage` directories for this profile, in
    /// command-line order (ADR-077).
    pub(crate) coverage: Vec<PathBuf>,
    /// Absolute, existing `--sarif` directories for this profile with the name of the
    /// standard their logs are of, in command-line order (ADR-076).
    pub(crate) sarif: Vec<(String, PathBuf)>,
    /// Absolute, existing `--artifact` files for this profile, each once (ADR-079).
    pub(crate) artifacts: Vec<PathBuf>,
}

impl Profile {
    pub(crate) fn snapshot(&self) -> ProfileSnapshot {
        ProfileSnapshot {
            build_profile_id: self.id.clone(),
            compile_commands: self.compile_commands.clone(),
            entry_count: self.entry_count,
        }
    }

    /// Record the database path as the user wrote it in the configuration
    /// file, not as it was found from the current directory (ADR-023).
    pub(crate) fn record_as_written(&mut self, written: &str) {
        self.compile_commands = posix_separators(written);
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.values()
    }

    /// The distinct working directories of the database's entries: what a
    /// relative path in a `.su` file may be relative to (ADR-074).
    pub(crate) fn directories(&self) -> BTreeSet<PathBuf> {
        self.entries
            .values()
            .map(|entry| entry.directory.clone())
            .collect()
    }

    /// The entry of `file`, if the database has one. Aliases of one file
    /// (symlinks) are the same file.
    pub(crate) fn entry_for(&self, file: &Path) -> Option<&Entry> {
        self.entries.get(&file_key(file))
    }
}

/// One `compile_commands.json` entry; `file` is resolved against `directory`
/// and lexically normalized.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) file: PathBuf,
    /// `file` as the database writes it.
    pub(crate) written: String,
    pub(crate) directory: PathBuf,
    pub(crate) arguments: Vec<String>,
}

fn file_key(file: &Path) -> PathBuf {
    file.canonicalize().unwrap_or_else(|_| file.to_path_buf())
}

impl Input {
    /// The configuration's `[rules]` (ADR-069). The standard of an exclusion must be `lcm`,
    /// `clang` or the standard of a `sarif` of some profile of the analysis (ADR-076).
    pub(crate) fn set_rules(
        &mut self,
        config: Option<&crate::config::Config>,
    ) -> Result<(), Failure> {
        let Some(config) = config else {
            self.rules = crate::config::Rules::default();
            return Ok(());
        };
        let imported: BTreeSet<&str> = self
            .profiles
            .iter()
            .flat_map(|profile| profile.sarif.iter().map(|(standard, _)| standard.as_str()))
            .collect();
        for (index, exclusion) in config.rules.exclusions.iter().enumerate() {
            let standard = exclusion.standard.as_str();
            if !exclusion.standard.is_builtin() && !imported.contains(standard) {
                return Err(Failure::invalid_config(
                    &config.path,
                    Some(&format!("rules.exclusions[{index}].rule")),
                    format!(
                        "{}: rules.exclusions[{index}].rule: the standard `{standard}` is not `lcm`, `clang` or a standard of a `sarif` of a profile of this analysis",
                        config.path.display()
                    ),
                ));
            }
        }
        self.rules = config.rules.clone();
        Ok(())
    }

    /// `specs` are the `--compile-commands [NAME=]PATH` values and
    /// `system_includes` the `--system-include [NAME=]DIR` values. Every
    /// failure is an input error (exit 10) whose message names the offending
    /// option value or entry.
    pub(crate) fn load(
        specs: &[String],
        system_includes: &[String],
        stack_usage: &[String],
        sarif: &[String],
        coverage: &[String],
        artifacts: &[String],
    ) -> Result<Self, Failure> {
        let mut named = Vec::with_capacity(specs.len());
        let mut names = BTreeSet::new();
        for spec in specs {
            let (name, path) = parse_spec(spec)?;
            if !names.insert(name.clone()) {
                return Err(Failure::input(
                    "duplicate_build_profile",
                    format!("build profile NAME `{name}` is given twice"),
                    json!({"name": name}),
                ));
            }
            named.push((name, path, spec));
        }
        let system_includes = system_includes
            .iter()
            .map(|spec| parse_system_include(spec, &names))
            .collect::<Result<Vec<_>, _>>()?;
        let stack_usage = stack_usage
            .iter()
            .map(|spec| parse_evidence(&STACK_USAGE, spec, &names))
            .collect::<Result<Vec<_>, _>>()?;
        let coverage = coverage
            .iter()
            .map(|spec| parse_evidence(&COVERAGE, spec, &names))
            .collect::<Result<Vec<_>, _>>()?;
        let artifacts = artifacts
            .iter()
            .map(|spec| parse_evidence(&ARTIFACT, spec, &names))
            .collect::<Result<Vec<_>, _>>()?;
        let sarif = sarif
            .iter()
            .map(|spec| parse_sarif(spec, &names))
            .collect::<Result<Vec<_>, _>>()?;

        let mut profiles = Vec::with_capacity(named.len());
        let mut files = Vec::new();
        let mut seen = BTreeSet::new();
        for (name, path, spec) in named {
            let database = read(&path)?;
            let mut entries = BTreeMap::new();
            let entry_count = database.entries.len() as u64;
            for entry in database.entries {
                let key = file_key(&entry.file);
                if seen.insert(key.clone()) {
                    files.push(entry.file.clone());
                }
                // Within one database two entries for the same file are
                // rejected as the same lexical path; symlink aliases keep the
                // later entry.
                entries.insert(key, entry);
            }
            let system_includes = system_includes
                .iter()
                .filter(|(profile, _)| profile.as_ref().is_none_or(|profile| *profile == name))
                .map(|(_, dir)| dir.clone())
                .collect();
            let stack_usage = stack_usage
                .iter()
                .filter(|(profile, _)| *profile == name)
                .map(|(_, dir)| dir.clone())
                .collect();
            let coverage = coverage
                .iter()
                .filter(|(profile, _)| *profile == name)
                .map(|(_, dir)| dir.clone())
                .collect();
            let sarif = sarif
                .iter()
                .filter(|(profile, _, _)| *profile == name)
                .map(|(_, standard, dir)| (standard.clone(), dir.clone()))
                .collect();
            let artifacts = distinct_artifacts(&name, &artifacts)?;
            profiles.push(Profile {
                id: name,
                compile_commands: posix_separators(path_of(spec)),
                entry_count,
                entries,
                system_includes,
                stack_usage,
                coverage,
                sarif,
                artifacts,
            });
        }
        Ok(Self {
            profiles,
            files,
            profile_stats: false,
            exclude: Vec::new(),
            embedded: crate::config::Embedded::default(),
            rules: crate::config::Rules::default(),
        })
    }
}

/// The PATH part of a `[NAME=]PATH` value.
fn path_of(spec: &str) -> &str {
    spec.split_once('=').map_or(spec, |(_, path)| path)
}

fn posix_separators(path: &str) -> String {
    if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.to_owned()
    }
}

pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Split at the first `=`: what precedes it is the NAME. Without `=` the NAME
/// is the database's parent directory name.
fn parse_spec(spec: &str) -> Result<(String, PathBuf), Failure> {
    let (name, path) = match spec.split_once('=') {
        Some((name, path)) => (Some(name), path),
        None => (None, spec),
    };
    if path.is_empty() {
        return Err(Failure::input(
            "invalid_compile_commands_option",
            format!("--compile-commands `{spec}` has no PATH"),
            json!({"option": spec}),
        ));
    }
    let path = PathBuf::from(path);
    let bad_name = |name: Option<&str>, message: String| {
        Failure::input(
            "invalid_build_profile_name",
            message,
            json!({"name": name, "option": spec}),
        )
    };
    let name = match name {
        Some(name) => name.to_owned(),
        None => {
            let absolute = std::path::absolute(&path).map_err(|err| {
                Failure::input(
                    "invalid_compile_commands_option",
                    format!("{}: {err}", path.display()),
                    json!({"option": spec}),
                )
            })?;
            normalize(&absolute)
                .parent()
                .and_then(Path::file_name)
                .and_then(|name| name.to_str())
                .map(str::to_owned)
                .ok_or_else(|| {
                    bad_name(
                        None,
                        format!(
                            "{}: the parent directory gives no build profile NAME; write NAME=PATH",
                            path.display()
                        ),
                    )
                })?
        }
    };
    if !valid_name(&name) {
        return Err(bad_name(
            Some(&name),
            format!(
                "build profile NAME `{name}` must match [A-Za-z0-9._-]+ (--compile-commands `{spec}`)"
            ),
        ));
    }
    Ok((name, path))
}

/// A `--system-include [NAME=]DIR` value, split like `--compile-commands`:
/// with a NAME it applies to that profile only, which must be one of `names`;
/// without one it applies to every profile.
fn parse_system_include(
    spec: &str,
    names: &BTreeSet<String>,
) -> Result<(Option<String>, PathBuf), Failure> {
    let (name, dir) = match spec.split_once('=') {
        Some((name, dir)) => (Some(name), dir),
        None => (None, spec),
    };
    if let Some(name) = name {
        if !valid_name(name) {
            return Err(Failure::input(
                "invalid_build_profile_name",
                format!(
                    "build profile NAME `{name}` must match [A-Za-z0-9._-]+ (--system-include `{spec}`)"
                ),
                json!({"name": name, "option": spec}),
            ));
        }
        if !names.contains(name) {
            return Err(Failure::input(
                "unknown_build_profile",
                format!(
                    "--system-include `{spec}` names build profile `{name}`, which no --compile-commands gives"
                ),
                json!({"name": name, "option": spec}),
            ));
        }
    }
    Ok((
        name.map(str::to_owned),
        resolve_system_include(Path::new(dir))?,
    ))
}

/// An option `NAME=PATH` that gives a profile evidence.
struct EvidenceOption {
    option: &'static str,
    /// The error code when PATH is not what the option takes.
    invalid: &'static str,
    /// PATH is a file, not a directory.
    file: bool,
}

const STACK_USAGE: EvidenceOption = EvidenceOption {
    option: "--stack-usage",
    invalid: "invalid_stack_usage",
    file: false,
};

const COVERAGE: EvidenceOption = EvidenceOption {
    option: "--coverage",
    invalid: "invalid_coverage",
    file: false,
};

const ARTIFACT: EvidenceOption = EvidenceOption {
    option: "--artifact",
    invalid: "invalid_artifact",
    file: true,
};

/// A `--stack-usage`, `--coverage` or `--artifact` value: the profile (one of `names`)
/// and the directory whose `*.su` or `*.info` files are its evidence, or the linked
/// ELF file (ADR-074, ADR-077, ADR-079).
fn parse_evidence(
    kind: &EvidenceOption,
    spec: &str,
    names: &BTreeSet<String>,
) -> Result<(String, PathBuf), Failure> {
    let option = kind.option;
    let value = if kind.file { "FILE" } else { "DIR" };
    let Some((name, path)) = spec.split_once('=') else {
        return Err(Failure::input(
            "usage_error",
            format!("{option} `{spec}` must be NAME={value}"),
            json!({"option": spec}),
        ));
    };
    if !valid_name(name) {
        return Err(Failure::input(
            "invalid_build_profile_name",
            format!("build profile NAME `{name}` must match [A-Za-z0-9._-]+ ({option} `{spec}`)"),
            json!({"name": name, "option": spec}),
        ));
    }
    if !names.contains(name) {
        return Err(Failure::input(
            "unknown_build_profile",
            format!(
                "{option} `{spec}` names build profile `{name}`, which no --compile-commands gives"
            ),
            json!({"name": name, "option": spec}),
        ));
    }
    let invalid = |message: String| Failure::input(kind.invalid, message, json!({"path": path}));
    let (exists, what) = if kind.file {
        (Path::new(path).is_file(), "file")
    } else {
        (Path::new(path).is_dir(), "directory")
    };
    if !exists {
        return Err(invalid(format!(
            "{option} {path} is not an existing {what}"
        )));
    }
    let absolute =
        std::path::absolute(path).map_err(|err| invalid(format!("{option} {path}: {err}")))?;
    Ok((name.to_owned(), absolute))
}

/// The `--artifact` files of the profile `name`; the same file twice is refused.
fn distinct_artifacts(name: &str, given: &[(String, PathBuf)]) -> Result<Vec<PathBuf>, Failure> {
    let mut seen = BTreeSet::new();
    given
        .iter()
        .filter(|(profile, _)| profile == name)
        .map(|(_, file)| {
            if !seen.insert(file_key(file)) {
                return Err(Failure::input(
                    "invalid_artifact",
                    format!(
                        "--artifact {} is given twice for build profile `{name}`",
                        file.display()
                    ),
                    json!({"path": file.to_string_lossy()}),
                ));
            }
            Ok(file.clone())
        })
        .collect()
}

/// A `--sarif NAME=STANDARD=DIR` value: the profile (one of `names`), the name of the
/// standard and the directory whose `*.sarif` files are the logs of the tool (ADR-076).
fn parse_sarif(spec: &str, names: &BTreeSet<String>) -> Result<(String, String, PathBuf), Failure> {
    let mut parts = spec.splitn(3, '=');
    let (Some(name), Some(standard), Some(dir)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(Failure::input(
            "usage_error",
            format!("--sarif `{spec}` must be NAME=STANDARD=DIR"),
            json!({"option": spec}),
        ));
    };
    if !valid_name(name) {
        return Err(Failure::input(
            "invalid_build_profile_name",
            format!("build profile NAME `{name}` must match [A-Za-z0-9._-]+ (--sarif `{spec}`)"),
            json!({"name": name, "option": spec}),
        ));
    }
    if !names.contains(name) {
        return Err(Failure::input(
            "unknown_build_profile",
            format!(
                "--sarif `{spec}` names build profile `{name}`, which no --compile-commands gives"
            ),
            json!({"name": name, "option": spec}),
        ));
    }
    crate::config::standard_name(standard).map_err(|message| {
        Failure::input(
            "invalid_config",
            format!("--sarif `{spec}`: {message}"),
            json!({"path": null, "key": "--sarif"}),
        )
    })?;
    let invalid = |message: String| Failure::input("invalid_sarif", message, json!({"path": dir}));
    if !Path::new(dir).is_dir() {
        return Err(invalid(format!(
            "--sarif {dir} is not an existing directory"
        )));
    }
    let absolute =
        std::path::absolute(dir).map_err(|err| invalid(format!("--sarif {dir}: {err}")))?;
    Ok((name.to_owned(), standard.to_owned(), absolute))
}

fn resolve_system_include(dir: &Path) -> Result<PathBuf, Failure> {
    let invalid = |message: String| {
        Failure::input(
            "invalid_system_include",
            message,
            json!({"path": dir.to_string_lossy()}),
        )
    };
    if !dir.is_dir() {
        return Err(invalid(format!(
            "--system-include {} is not an existing directory",
            dir.display()
        )));
    }
    std::path::absolute(dir)
        .map_err(|err| invalid(format!("--system-include {}: {err}", dir.display())))
}

#[derive(Debug)]
struct Database {
    /// Entries in document order; no two have the same resolved file.
    entries: Vec<Entry>,
}

fn read(path: &Path) -> Result<Database, Failure> {
    let io = |message: String| {
        Failure::input(
            "compile_commands_io",
            format!("{}: {message}", path.display()),
            json!({"path": path.to_string_lossy()}),
        )
    };
    if !fs::metadata(path)
        .map_err(|err| io(err.to_string()))?
        .is_file()
    {
        return Err(io("not a regular file".into()));
    }
    let text = fs::read_to_string(path).map_err(|err| io(err.to_string()))?;
    parse(&text).map_err(|err| {
        Failure::input(
            "invalid_compile_commands",
            format!("{}: {}", path.display(), err.message),
            json!({"path": path.to_string_lossy(), "entry": err.entry, "entries": err.entries}),
        )
    })
}

/// A database that cannot be used, with the entry (or the two entries) at fault
/// when known.
#[derive(Debug)]
struct ParseError {
    message: String,
    entry: Option<usize>,
    entries: Option<[usize; 2]>,
}

fn parse(text: &str) -> Result<Database, ParseError> {
    let entries: Vec<Box<RawValue>> = serde_json::from_str(text).map_err(|err| ParseError {
        message: format!("not a JSON array of entries: {err}"),
        entry: None,
        entries: None,
    })?;
    let mut parsed = Vec::with_capacity(entries.len());
    let mut first_index = BTreeMap::new();
    for (index, entry) in entries.iter().enumerate() {
        let entry = parse_entry(entry.get()).map_err(|err| ParseError {
            message: format!("entry {index}: {err}"),
            entry: Some(index),
            entries: None,
        })?;
        if let Some(first) = first_index.insert(entry.file.clone(), index) {
            return Err(ParseError {
                message: format!(
                    "entries {first} and {index} are the same file {}",
                    entry.file.display()
                ),
                entry: None,
                entries: Some([first, index]),
            });
        }
        parsed.push(entry);
    }
    Ok(Database { entries: parsed })
}

/// An entry's keys in document order. Unlike `serde_json::Value`, duplicate
/// keys are kept, so they can be rejected.
struct Keys(Vec<(String, Value)>);

impl<'de> Deserialize<'de> for Keys {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct KeysVisitor;
        impl<'de> Visitor<'de> for KeysVisitor {
            type Value = Keys;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Keys, A::Error> {
                let mut pairs: Vec<(String, Value)> = Vec::new();
                while let Some(key) = map.next_key::<String>()? {
                    if pairs.iter().any(|(seen, _)| *seen == key) {
                        return Err(de::Error::custom(format!("duplicate key `{key}`")));
                    }
                    pairs.push((key, map.next_value()?));
                }
                Ok(Keys(pairs))
            }
        }
        deserializer.deserialize_map(KeysVisitor)
    }
}

/// Validate one entry.
fn parse_entry(text: &str) -> Result<Entry, String> {
    let Keys(pairs) = serde_json::from_str(text).map_err(|err| err.to_string())?;
    if let Some((key, _)) = pairs.iter().find(|(key, _)| {
        !matches!(
            key.as_str(),
            "directory" | "file" | "arguments" | "command" | "output"
        )
    }) {
        return Err(format!("unknown key `{key}`"));
    }
    let get = |key: &str| pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v);
    let string = |key: &str| -> Result<Option<&str>, String> {
        get(key)
            .map(|value| {
                value
                    .as_str()
                    .ok_or_else(|| format!("`{key}` must be a string"))
            })
            .transpose()
    };
    let require = |key: &str| -> Result<&str, String> {
        string(key)?
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("missing or empty key `{key}`"))
    };

    let directory = PathBuf::from(require("directory")?);
    if !directory.is_absolute() {
        return Err("`directory` must be an absolute path".into());
    }
    let written = require("file")?;
    let file = normalize(&directory.join(written));
    string("output")?;

    let argv = match (get("arguments"), string("command")?) {
        (Some(Value::Array(arguments)), None) => arguments
            .iter()
            .map(|argument| {
                argument
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| "`arguments` must contain only strings".to_owned())
            })
            .collect::<Result<Vec<_>, _>>()?,
        (Some(_), None) => return Err("`arguments` must be an array".into()),
        (None, Some(command)) => split_command(command)?,
        _ => return Err("exactly one of `arguments` and `command` is required".into()),
    };
    if argv.is_empty() {
        return Err("the compile command is empty".into());
    }
    Ok(Entry {
        file,
        written: written.to_owned(),
        directory,
        arguments: argv,
    })
}

/// POSIX shell word splitting without expansion: whitespace separates words;
/// single quotes are literal; in double quotes a backslash escapes only
/// `$`, `` ` ``, `"`, `\` and a newline; elsewhere a backslash escapes the
/// next character, and backslash-newline continues the line.
fn split_command(command: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\n' => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            '\\' => match chars.next() {
                None => return Err("`command` ends with a backslash".into()),
                Some('\n') => {}
                Some(next) => {
                    word.push(next);
                    in_word = true;
                }
            },
            '\'' => {
                in_word = true;
                loop {
                    match chars.next() {
                        None => return Err("`command` has an unterminated single quote".into()),
                        Some('\'') => break,
                        Some(next) => word.push(next),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        None => return Err("`command` has an unterminated double quote".into()),
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            None => return Err("`command` has an unterminated double quote".into()),
                            Some('\n') => {}
                            Some(next @ ('$' | '`' | '"' | '\\')) => word.push(next),
                            Some(next) => {
                                word.push('\\');
                                word.push(next);
                            }
                        },
                        Some(next) => word.push(next),
                    }
                }
            }
            _ => {
                word.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(word);
    }
    Ok(words)
}

/// Drop `.` and apply `..` without touching the file system (no symlink
/// resolution).
pub(crate) fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
#[path = "compile_commands_tests.rs"]
mod tests;
