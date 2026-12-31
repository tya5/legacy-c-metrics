//! The configuration file `lcm.toml` (ADR-023, M2). Only the keys of
//! `lcm.toml.example` are accepted; an unknown key or a value of another type
//! is `invalid_config`, never skipped.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use lcm_core::RuleStandard;
use sha2::{Digest, Sha256};
use toml::Value;

use crate::compile_commands::valid_name;
use crate::failure::Failure;

/// A root-relative POSIX glob: `*` and `?` stay inside one path segment, a
/// segment of `**` matches any number of segments (also none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Glob(Vec<String>);

impl Glob {
    fn parse(pattern: &str) -> Result<Self, &'static str> {
        if pattern.contains('\\') {
            return Err("a glob uses `/`, not `\\`");
        }
        // Only `*`, `?` and `**` are special; anything else that globs use
        // elsewhere is refused instead of silently matching nothing.
        if pattern.contains(['[', ']', '{', '}']) {
            return Err("a glob may use only `*`, `?` and `**` (no `[]` or `{}`)");
        }
        let segments: Vec<&str> = pattern.split('/').collect();
        if segments.iter().any(|segment| segment.is_empty()) {
            return Err("a glob has no empty segment and is relative to the root");
        }
        if segments
            .iter()
            .any(|segment| matches!(*segment, "." | ".."))
        {
            return Err("a glob has no `.` or `..` segment");
        }
        Ok(Self(segments.into_iter().map(str::to_owned).collect()))
    }

    pub(crate) fn matches(&self, path: &str) -> bool {
        let path: Vec<&str> = path.split('/').collect();
        let pattern: Vec<&str> = self.0.iter().map(String::as_str).collect();
        segments_match(&pattern, &path)
    }
}

fn segments_match(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|skip| segments_match(rest, &path[skip..])),
        Some((segment, rest)) => path
            .split_first()
            .is_some_and(|(name, tail)| wildcard(segment, name) && segments_match(rest, tail)),
    }
}

/// `*` (any run of characters) and `?` (one character) within one segment.
fn wildcard(pattern: &str, text: &str) -> bool {
    fn go(pattern: &[char], text: &[char]) -> bool {
        match pattern.split_first() {
            None => text.is_empty(),
            Some(('*', rest)) => (0..=text.len()).any(|skip| go(rest, &text[skip..])),
            Some(('?', rest)) => text.split_first().is_some_and(|(_, tail)| go(rest, tail)),
            Some((c, rest)) => text
                .split_first()
                .is_some_and(|(t, tail)| t == c && go(rest, tail)),
        }
    }
    go(
        &pattern.chars().collect::<Vec<_>>(),
        &text.chars().collect::<Vec<_>>(),
    )
}

/// Counts the files a configuration's `exclude` leaves out (ADR-023).
pub(crate) struct Excluder<'a> {
    globs: &'a [Glob],
    /// The paths excluded so far: a file is counted once however often it is
    /// met (an input file the units also read, ADR-024).
    excluded: BTreeSet<String>,
}

impl<'a> Excluder<'a> {
    pub(crate) fn new(globs: &'a [Glob]) -> Self {
        Self {
            globs,
            excluded: BTreeSet::new(),
        }
    }

    /// Whether `relative` (a root-relative POSIX path) is excluded, not counted.
    pub(crate) fn matches(&self, relative: &str) -> bool {
        self.globs.iter().any(|glob| glob.matches(relative))
    }

    /// Whether `relative` (a root-relative POSIX path) is excluded; counted.
    pub(crate) fn excludes(&mut self, relative: &str) -> bool {
        let excluded = self.matches(relative);
        if excluded {
            self.excluded.insert(relative.to_owned());
        }
        excluded
    }

    /// How many distinct files were excluded.
    pub(crate) fn count(&self) -> u64 {
        self.excluded.len() as u64
    }
}

/// `[[profiles]]`: a build profile, as `--compile-commands NAME=PATH` and
/// `--system-include NAME=DIR` would give it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConfigProfile {
    pub(crate) name: String,
    /// The database path as written in the file (recorded in the snapshot).
    pub(crate) recorded: String,
    /// The same path joined to the configuration file's directory, to read it.
    pub(crate) compile_commands: String,
    pub(crate) system_include: Vec<String>,
    /// `stack_usage` (ADR-074): the directories of the `.su` files, joined to the
    /// configuration file's directory.
    pub(crate) stack_usage: Vec<String>,
    /// `coverage` (ADR-077): the directories of the LCOV tracefiles, joined to the
    /// configuration file's directory.
    pub(crate) coverage: Vec<String>,
    /// `sarif` (ADR-076): the standard's name and a directory of its SARIF logs, joined to
    /// the configuration file's directory; in the order of the standards' names.
    pub(crate) sarif: Vec<(String, String)>,
    /// `artifacts` (ADR-079): the linked ELF files, joined to the configuration file's
    /// directory.
    pub(crate) artifacts: Vec<String>,
}

/// `[[modules]]` (ADR-040): the files of a module are those that match any of its globs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConfigModule {
    pub(crate) id: String,
    pub(crate) paths: Vec<Glob>,
}

impl ConfigModule {
    pub(crate) fn contains(&self, path: &str) -> bool {
        self.paths.iter().any(|glob| glob.matches(path))
    }
}

/// `[embedded]` (ADR-067): the names `HEAP_API_COUNT` and `BLOCKING_CALL_COUNT`
/// look for among the calls.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Embedded {
    /// `heap_apis`: added to the standard heap functions.
    pub(crate) heap_apis: BTreeSet<String>,
    /// `blocking_apis`; `None` when the key is absent (an empty array is a list).
    pub(crate) blocking_apis: Option<BTreeSet<String>>,
    /// `isr_names` (ADR-068): the patterns a function's Clang name is matched
    /// against to find interrupt handlers; none when the key is absent.
    pub(crate) isr_names: BTreeSet<NamePattern>,
    /// `register_types` (ADR-071): the patterns a type name on an access's
    /// walk is matched against to find register accesses.
    pub(crate) register_types: BTreeSet<NamePattern>,
    /// `register_variables` (ADR-071): the patterns the variable an access's
    /// walk ends at is matched against.
    pub(crate) register_variables: BTreeSet<NamePattern>,
}

/// A name pattern of `[embedded]` (`isr_names`, ADR-068; `register_types` and
/// `register_variables`, ADR-071): identifier characters and `*`, which
/// matches any run of characters (also none), against the whole name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct NamePattern(String);

impl NamePattern {
    /// `None` unless the pattern is one or more identifier characters and `*`.
    fn parse(pattern: &str) -> Option<Self> {
        (!pattern.is_empty()
            && pattern
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '*'))
        .then(|| Self(pattern.to_owned()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// Does the whole of `name` match the pattern?
    pub(crate) fn matches(&self, name: &str) -> bool {
        let mut parts = self.0.split('*');
        let first = parts.next().expect("split yields at least one part");
        let Some(mut rest) = name.strip_prefix(first) else {
            return false;
        };
        let mut parts: Vec<&str> = parts.collect();
        // Without a `*` the pattern is the whole name.
        let Some(last) = parts.pop() else {
            return rest.is_empty();
        };
        for part in parts {
            match rest.find(part) {
                Some(at) => rest = &rest[at + part.len()..],
                None => return false,
            }
        }
        rest.len() >= last.len() && rest.ends_with(last)
    }
}

/// `[rules]` and `[[rules.exclusions]]` (ADR-069).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Rules {
    /// `banned_apis`: the functions the rule `lcm:banned-api` finds calls of.
    pub(crate) banned_apis: BTreeSet<String>,
    /// In the order written: the first that covers a finding suppresses it.
    pub(crate) exclusions: Vec<RuleExclusion>,
    /// `fail_on` (ADR-070), in the order written: the rules whose findings `lcm findings`
    /// counts as failing. `lcm analyze`, `lcm gate` and `lcm report` do not use it.
    pub(crate) fail_on: Vec<(RuleStandard, String)>,
}

/// `[[rules.exclusions]]`: findings of one rule in the files of its globs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RuleExclusion {
    pub(crate) standard: RuleStandard,
    pub(crate) rule_id: String,
    pub(crate) paths: Vec<Glob>,
    pub(crate) reason: String,
}

impl Rules {
    /// The first exclusion that covers a finding, and its number (from 0).
    pub(crate) fn exclusion_of(
        &self,
        standard: &RuleStandard,
        rule_id: &str,
        path: &str,
    ) -> Option<(usize, &RuleExclusion)> {
        self.exclusions
            .iter()
            .enumerate()
            .find(|(_, exclusion)| exclusion.covers(standard, rule_id, path))
    }
}

/// The name a user gives a standard whose SARIF logs are imported (ADR-076): lowercase
/// letters, digits, `-` and `_`, starting with a lowercase letter or a digit; not `lcm` or
/// `clang`, which are the names of the rules `lcm` has itself.
pub(crate) fn standard_name(name: &str) -> Result<(), String> {
    let mut chars = name.chars();
    let starts = chars
        .next()
        .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit());
    let rest = chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !starts || !rest {
        return Err(format!(
            "the standard's name `{name}` must be lowercase letters, digits, `-` and `_`, starting with a lowercase letter or a digit"
        ));
    }
    if matches!(name, "lcm" | "clang") {
        return Err(format!(
            "`{name}` is the name of rules lcm has itself; name the standard of the imported tool otherwise"
        ));
    }
    Ok(())
}

impl RuleExclusion {
    pub(crate) fn covers(&self, standard: &RuleStandard, rule_id: &str, path: &str) -> bool {
        self.standard == *standard
            && self.rule_id == rule_id
            && self.paths.iter().any(|glob| glob.matches(path))
    }
}

#[derive(Debug)]
pub(crate) struct Config {
    /// The file as it was located, for the errors that name it.
    pub(crate) path: PathBuf,
    /// Where it is recorded in the snapshot: root-relative POSIX under the
    /// root, else the path as located.
    pub(crate) display: String,
    /// `sha256:<hex>` of the file's bytes.
    pub(crate) sha256: String,
    pub(crate) exclude: Vec<Glob>,
    /// `analysis.require_complete`; false when absent.
    pub(crate) require_complete: bool,
    pub(crate) profiles: Vec<ConfigProfile>,
    /// `[[modules]]`; `lcm report --group-by module` only (`lcm analyze` and
    /// `lcm gate` accept them and do not use them).
    pub(crate) modules: Vec<ConfigModule>,
    /// `[embedded]` (ADR-067).
    pub(crate) embedded: Embedded,
    /// `[rules]` and `[[rules.exclusions]]` (ADR-069).
    pub(crate) rules: Rules,
    /// `[[gate.rules]]` and `[[gate.exceptions]]` (ADR-036); `lcm gate` only.
    pub(crate) gate: crate::gate_config::GateConfig,
    /// `[persistent]` and `[[persistent.exceptions]]` (ADR-107); `lcm layout` only.
    pub(crate) persistent: crate::persistent_config::Persistent,
}

/// `--config PATH`, else `lcm.toml` directly under the root if it exists, else
/// none. `root` is the `--root` option (default: the current directory).
pub(crate) fn load(
    explicit: Option<&Path>,
    root: Option<&Path>,
) -> Result<Option<Config>, Failure> {
    let root = match root {
        Some(root) => root.to_path_buf(),
        None => std::env::current_dir().map_err(|err| {
            Failure::input(
                "invalid_root",
                format!("cannot read the current directory: {err}"),
                serde_json::json!({"path": null}),
            )
        })?,
    };
    let path = match explicit {
        Some(path) => path.to_path_buf(),
        None => {
            let default = root.join("lcm.toml");
            if !default.is_file() {
                return Ok(None);
            }
            default
        }
    };
    let bytes = std::fs::read(&path).map_err(|err| {
        Failure::invalid_config(&path, None, format!("{}: {err}", path.display()))
    })?;
    let text = std::str::from_utf8(&bytes).map_err(|_| {
        Failure::invalid_config(
            &path,
            None,
            format!("{} is not valid UTF-8", path.display()),
        )
    })?;
    let table: toml::Table = text.parse().map_err(|err| {
        Failure::invalid_config(&path, None, format!("{}: {err}", path.display()))
    })?;
    let directory = path.parent().unwrap_or(Path::new("")).to_path_buf();
    let mut config = parse(&path, &directory, &table)?;
    config.sha256 = format!("sha256:{:x}", Sha256::digest(&bytes));
    config.display = display(&path, &root);
    config.path = path;
    Ok(Some(config))
}

/// Root-relative POSIX when the file is under the root (symlinks resolved).
fn display(path: &Path, root: &Path) -> String {
    let relative = path
        .canonicalize()
        .ok()
        .zip(root.canonicalize().ok())
        .and_then(|(path, root)| path.strip_prefix(root).ok().map(Path::to_path_buf))
        .and_then(|relative| {
            relative
                .components()
                .map(|c| c.as_os_str().to_str())
                .collect::<Option<Vec<_>>>()
                .map(|parts| parts.join("/"))
        });
    relative.unwrap_or_else(|| path.to_string_lossy().replace('\\', "/"))
}

fn parse(path: &Path, directory: &Path, table: &toml::Table) -> Result<Config, Failure> {
    let bad = |key: &str, message: &str| {
        Failure::invalid_config(
            path,
            Some(key),
            format!("{}: {key}: {message}", path.display()),
        )
    };
    unknown_keys(
        table,
        &[
            "analysis",
            "embedded",
            "gate",
            "modules",
            "persistent",
            "profiles",
            "rules",
        ],
        "",
        &bad,
    )?;
    let mut config = Config {
        path: PathBuf::new(),
        display: String::new(),
        sha256: String::new(),
        exclude: Vec::new(),
        require_complete: false,
        profiles: Vec::new(),
        modules: Vec::new(),
        embedded: Embedded::default(),
        rules: Rules::default(),
        gate: crate::gate_config::GateConfig::default(),
        persistent: Default::default(),
    };
    if let Some(gate) = table.get("gate") {
        config.gate = crate::gate_config::parse(gate, &bad)?;
    }
    if let Some(persistent) = table.get("persistent") {
        config.persistent = crate::persistent_config::parse(persistent, &bad)?;
    }
    if let Some(analysis) = table.get("analysis") {
        let analysis = analysis
            .as_table()
            .ok_or_else(|| bad("analysis", "must be a table"))?;
        unknown_keys(
            analysis,
            &["exclude", "require_complete"],
            "analysis.",
            &bad,
        )?;
        if let Some(exclude) = analysis.get("exclude") {
            let key = "analysis.exclude";
            let patterns =
                strings(exclude).ok_or_else(|| bad(key, "must be an array of strings"))?;
            for (index, pattern) in patterns.iter().enumerate() {
                let glob = Glob::parse(pattern)
                    .map_err(|message| bad(&format!("{key}[{index}]"), message))?;
                config.exclude.push(glob);
            }
        }
        if let Some(value) = analysis.get("require_complete") {
            config.require_complete = value
                .as_bool()
                .ok_or_else(|| bad("analysis.require_complete", "must be a boolean"))?;
        }
    }
    if let Some(embedded) = table.get("embedded") {
        let embedded = embedded
            .as_table()
            .ok_or_else(|| bad("embedded", "must be a table"))?;
        unknown_keys(
            embedded,
            &[
                "blocking_apis",
                "heap_apis",
                "isr_names",
                "register_types",
                "register_variables",
            ],
            "embedded.",
            &bad,
        )?;
        let names = |key: &str| -> Result<Option<BTreeSet<String>>, Failure> {
            let Some(value) = embedded.get(key) else {
                return Ok(None);
            };
            let at = format!("embedded.{key}");
            let names = strings(value).ok_or_else(|| bad(&at, "must be an array of strings"))?;
            for (index, name) in names.iter().enumerate() {
                if !is_identifier(name) {
                    return Err(bad(
                        &format!("{at}[{index}]"),
                        "must be a C identifier ([A-Za-z_][A-Za-z0-9_]*)",
                    ));
                }
            }
            Ok(Some(names.into_iter().map(str::to_owned).collect()))
        };
        let patterns = |key: &str| -> Result<BTreeSet<NamePattern>, Failure> {
            let Some(value) = embedded.get(key) else {
                return Ok(BTreeSet::new());
            };
            let at = format!("embedded.{key}");
            strings(value)
                .ok_or_else(|| bad(&at, "must be an array of strings"))?
                .iter()
                .enumerate()
                .map(|(index, pattern)| {
                    NamePattern::parse(pattern).ok_or_else(|| {
                        bad(
                            &format!("{at}[{index}]"),
                            "must be identifier characters and `*` ([A-Za-z0-9_*]+)",
                        )
                    })
                })
                .collect()
        };
        config.embedded = Embedded {
            heap_apis: names("heap_apis")?.unwrap_or_default(),
            blocking_apis: names("blocking_apis")?,
            isr_names: patterns("isr_names")?,
            register_types: patterns("register_types")?,
            register_variables: patterns("register_variables")?,
        };
    }
    if let Some(rules) = table.get("rules") {
        config.rules = parse_rules(rules, &bad)?;
    }
    if let Some(profiles) = table.get("profiles") {
        let profiles = profiles
            .as_array()
            .ok_or_else(|| bad("profiles", "must be an array of tables ([[profiles]])"))?;
        for (index, profile) in profiles.iter().enumerate() {
            let at = |key: &str| format!("profiles[{index}].{key}");
            let profile = profile
                .as_table()
                .ok_or_else(|| bad(&format!("profiles[{index}]"), "must be a table"))?;
            unknown_keys(
                profile,
                &[
                    "name",
                    "compile_commands",
                    "system_include",
                    "stack_usage",
                    "coverage",
                    "sarif",
                    "artifacts",
                ],
                &format!("profiles[{index}]."),
                &bad,
            )?;
            let text = |key: &str| -> Result<&str, Failure> {
                profile
                    .get(key)
                    .ok_or_else(|| bad(&at(key), "is required"))?
                    .as_str()
                    .ok_or_else(|| bad(&at(key), "must be a string"))
            };
            let name = text("name")?;
            if !valid_name(name) {
                return Err(bad(&at("name"), "must match [A-Za-z0-9._-]+"));
            }
            let written = text("compile_commands")?;
            let compile_commands = join(directory, written);
            if config.profiles.iter().any(|other| other.name == name) {
                return Err(bad(&at("name"), "is used by an earlier profile"));
            }
            let system_include = match profile.get("system_include") {
                None => Vec::new(),
                Some(value) => strings(value)
                    .ok_or_else(|| bad(&at("system_include"), "must be an array of strings"))?
                    .into_iter()
                    .map(|dir| join(directory, dir))
                    .collect(),
            };
            let stack_usage = match profile.get("stack_usage") {
                None => Vec::new(),
                Some(value) => strings(value)
                    .ok_or_else(|| bad(&at("stack_usage"), "must be an array of strings"))?
                    .into_iter()
                    .map(|dir| join(directory, dir))
                    .collect(),
            };
            let coverage = match profile.get("coverage") {
                None => Vec::new(),
                Some(value) => strings(value)
                    .ok_or_else(|| bad(&at("coverage"), "must be an array of strings"))?
                    .into_iter()
                    .map(|dir| join(directory, dir))
                    .collect(),
            };
            let artifacts = match profile.get("artifacts") {
                None => Vec::new(),
                Some(value) => strings(value)
                    .ok_or_else(|| bad(&at("artifacts"), "must be an array of strings"))?
                    .into_iter()
                    .map(|file| join(directory, file))
                    .collect(),
            };
            let mut sarif = Vec::new();
            if let Some(value) = profile.get("sarif") {
                let table = value.as_table().ok_or_else(|| {
                    bad(
                        &at("sarif"),
                        "must be a table from a standard's name to an array of directories",
                    )
                })?;
                for (standard, directories) in table {
                    let at = format!("{}.{standard}", at("sarif"));
                    standard_name(standard).map_err(|message| bad(&at, &message))?;
                    let directories = strings(directories)
                        .ok_or_else(|| bad(&at, "must be an array of strings"))?;
                    sarif.extend(
                        directories
                            .into_iter()
                            .map(|dir| (standard.clone(), join(directory, dir))),
                    );
                }
            }
            config.profiles.push(ConfigProfile {
                name: name.to_owned(),
                recorded: written.to_owned(),
                compile_commands,
                system_include,
                stack_usage,
                coverage,
                sarif,
                artifacts,
            });
        }
    }
    if let Some(modules) = table.get("modules") {
        let modules = modules
            .as_array()
            .ok_or_else(|| bad("modules", "must be an array of tables ([[modules]])"))?;
        for (index, module) in modules.iter().enumerate() {
            let at = |key: &str| format!("modules[{index}].{key}");
            let module = module
                .as_table()
                .ok_or_else(|| bad(&format!("modules[{index}]"), "must be a table"))?;
            unknown_keys(
                module,
                &["id", "paths"],
                &format!("modules[{index}]."),
                &bad,
            )?;
            let id = module
                .get("id")
                .ok_or_else(|| bad(&at("id"), "is required"))?
                .as_str()
                .ok_or_else(|| bad(&at("id"), "must be a string"))?;
            if id.is_empty() {
                return Err(bad(&at("id"), "must not be empty"));
            }
            if config.modules.iter().any(|other| other.id == id) {
                return Err(bad(&at("id"), "is used by an earlier module"));
            }
            let patterns = strings(
                module
                    .get("paths")
                    .ok_or_else(|| bad(&at("paths"), "is required"))?,
            )
            .ok_or_else(|| bad(&at("paths"), "must be an array of strings"))?;
            if patterns.is_empty() {
                return Err(bad(&at("paths"), "needs at least one glob"));
            }
            let mut paths = Vec::new();
            for (position, pattern) in patterns.iter().enumerate() {
                paths
                    .push(Glob::parse(pattern).map_err(|message| {
                        bad(&format!("{}[{position}]", at("paths")), message)
                    })?);
            }
            config.modules.push(ConfigModule {
                id: id.to_owned(),
                paths,
            });
        }
    }
    Ok(config)
}

/// The `rules` table (ADR-069).
fn parse_rules(rules: &Value, bad: &dyn Fn(&str, &str) -> Failure) -> Result<Rules, Failure> {
    let rules = rules
        .as_table()
        .ok_or_else(|| bad("rules", "must be a table"))?;
    unknown_keys(
        rules,
        &["banned_apis", "exclusions", "fail_on"],
        "rules.",
        bad,
    )?;
    let mut parsed = Rules::default();
    if let Some(value) = rules.get("banned_apis") {
        let at = "rules.banned_apis";
        let names = strings(value).ok_or_else(|| bad(at, "must be an array of strings"))?;
        for (index, name) in names.iter().enumerate() {
            if !is_identifier(name) {
                return Err(bad(
                    &format!("{at}[{index}]"),
                    "must be a C identifier ([A-Za-z_][A-Za-z0-9_]*)",
                ));
            }
        }
        parsed.banned_apis = names.into_iter().map(str::to_owned).collect();
    }
    if let Some(value) = rules.get("fail_on") {
        let at = "rules.fail_on";
        let names = strings(value).ok_or_else(|| bad(at, "must be an array of strings"))?;
        for (index, name) in names.iter().enumerate() {
            let rule = crate::findings::parse_rule(name)
                .map_err(|message| bad(&format!("{at}[{index}]"), &message))?;
            if parsed.fail_on.contains(&rule) {
                return Err(bad(
                    &format!("{at}[{index}]"),
                    &format!("`{name}` is already in the list"),
                ));
            }
            parsed.fail_on.push(rule);
        }
    }
    if let Some(exclusions) = rules.get("exclusions") {
        let exclusions = exclusions.as_array().ok_or_else(|| {
            bad(
                "rules.exclusions",
                "must be an array of tables ([[rules.exclusions]])",
            )
        })?;
        for (index, exclusion) in exclusions.iter().enumerate() {
            let at = |key: &str| format!("rules.exclusions[{index}].{key}");
            let exclusion = exclusion
                .as_table()
                .ok_or_else(|| bad(&format!("rules.exclusions[{index}]"), "must be a table"))?;
            unknown_keys(
                exclusion,
                &["paths", "reason", "rule"],
                &format!("rules.exclusions[{index}]."),
                bad,
            )?;
            let text = |key: &str| -> Result<&str, Failure> {
                exclusion
                    .get(key)
                    .ok_or_else(|| bad(&at(key), "is required"))?
                    .as_str()
                    .ok_or_else(|| bad(&at(key), "must be a string"))
            };
            let rule = text("rule")?;
            let (standard, rule_id) =
                crate::findings::parse_rule(rule).map_err(|message| bad(&at("rule"), &message))?;
            let reason = text("reason")?;
            if reason.trim().is_empty() {
                return Err(bad(&at("reason"), "must not be empty"));
            }
            let patterns = strings(
                exclusion
                    .get("paths")
                    .ok_or_else(|| bad(&at("paths"), "is required"))?,
            )
            .ok_or_else(|| bad(&at("paths"), "must be an array of strings"))?;
            if patterns.is_empty() {
                return Err(bad(&at("paths"), "needs at least one glob"));
            }
            let mut paths = Vec::new();
            for (position, pattern) in patterns.iter().enumerate() {
                paths
                    .push(Glob::parse(pattern).map_err(|message| {
                        bad(&format!("{}[{position}]", at("paths")), message)
                    })?);
            }
            parsed.exclusions.push(RuleExclusion {
                standard,
                rule_id,
                paths,
                reason: reason.to_owned(),
            });
        }
    }
    Ok(parsed)
}

/// A C identifier: ASCII letters, digits and `_`, not starting with a digit.
fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A relative path is relative to the configuration file's directory.
fn join(directory: &Path, path: &str) -> String {
    let joined: PathBuf = directory.join(path);
    joined.to_string_lossy().into_owned()
}

fn strings(value: &Value) -> Option<Vec<&str>> {
    value.as_array()?.iter().map(Value::as_str).collect()
}

pub(crate) fn unknown_keys(
    table: &toml::Table,
    known: &[&str],
    prefix: &str,
    bad: &dyn Fn(&str, &str) -> Failure,
) -> Result<(), Failure> {
    match table.keys().find(|key| !known.contains(&key.as_str())) {
        Some(key) => Err(bad(
            &format!("{prefix}{key}"),
            "is not a key lcm.toml accepts",
        )),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
