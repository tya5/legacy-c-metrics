//! `lcm impact` (ADR-085): what a change of one variable or function may
//! reach, from the stored call edges and uses of variables, one step; with
//! `--callers` the calls are followed to the top (ADR-117).

mod base;
mod callers;

pub(crate) use base::prepare_base;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use callers::Graph;
use lcm_core::{
    Impact, ImpactCounts, ImpactLimit, ImpactLimitReason, ImpactPosition, ImpactRelation,
    ImpactRow, ImpactUncompiled, SymbolTargetKind, VariableUsage,
};
use lcm_storage::{Error, ImpactFunction, ImpactUse, StoredSnapshot};
use serde_json::{Value, json};

use crate::completeness::incomplete_units;
use crate::csv::{Column, keys};
use crate::failure::Failure;
use crate::report::Modules;
use crate::rows::Stop;

/// What `--variable` or `--function` names.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Changed<'a> {
    Variable(&'a str),
    Function(&'a str),
}

/// A variable as the uses name it in one profile: the file of its definition
/// (`None`: in no analyzed file).
type Variable = (String, Option<String>);

pub(crate) fn prepare(
    db: &Path,
    snapshot: Option<i64>,
    changed: Changed,
    config: Option<&Path>,
    callers: bool,
) -> Result<(Impact, Vec<Vec<String>>), Failure> {
    let unreadable = |err| crate::report::unreadable(db, err);
    let modules = Modules::load(config)?;
    let stored = StoredSnapshot::open(db, snapshot).map_err(unreadable)?;
    let profiles = stored.profiles().map_err(unreadable)?;
    if profiles.is_empty() {
        return Err(Failure::build_profile_required(
            stored.snapshot_id(),
            "variable uses and calls",
        ));
    }
    let mut found = Found::default();
    // The calls of the whole snapshot, read once, where the calls are followed.
    let graph = (callers || matches!(changed, Changed::Function(_)))
        .then(|| Graph::load(&stored))
        .transpose()
        .map_err(unreadable)?;
    // By profile: the functions whose callers `--callers` follows.
    let mut starts: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut uncompiled = match changed {
        Changed::Variable(given) => {
            let (path, name) = split(given);
            let files = stored.files_defining(name).map_err(unreadable)?;
            let uses = stored.uses_named(name).map_err(unreadable)?;
            // Without a file, a name no analyzed file defines is one too.
            let known = match path {
                Some(path) => files.iter().any(|file| file == path),
                None => !files.is_empty() || !uses.is_empty(),
            };
            if !known {
                return Err(unknown("variable", given, stored.file_count()));
            }
            if path.is_none() && files.len() > 1 {
                return Err(ambiguous("variable", name, &files));
            }
            found
                .variable(&stored, path.map(str::to_owned), name, uses, &files)
                .map_err(unreadable)?;
            let uncompiled = written(&stored, name, path, &files).map_err(unreadable)?;
            for row in found.rows.values() {
                if let Some(id) = &row.entity_id {
                    let ids = starts.entry(row.build_profile_id.clone()).or_default();
                    ids.insert(id.clone());
                }
            }
            uncompiled
        }
        Changed::Function(given) => {
            let (path, name) = split(given);
            let functions = stored.functions_named(name, path).map_err(unreadable)?;
            let files: BTreeSet<&String> = functions.iter().map(|one| &one.path).collect();
            if files.is_empty() {
                return Err(unknown("function", given, stored.file_count()));
            }
            if files.len() > 1 {
                let files: Vec<String> = files.into_iter().cloned().collect();
                return Err(ambiguous("function", name, &files));
            }
            let graph = graph.as_ref().expect("a function's calls are read");
            found
                .function(&stored, graph, &functions)
                .map_err(unreadable)?;
            if callers {
                let own: BTreeSet<&String> = functions.iter().map(|one| &one.id).collect();
                for (profile, id) in stored.compiled_functions().map_err(unreadable)? {
                    if own.contains(&id) {
                        starts.entry(profile).or_default().insert(id);
                    }
                }
            }
            functions_written(&stored, graph, &functions, Some(name)).map_err(unreadable)?
        }
    };
    let mut followed = match (&graph, callers) {
        (Some(graph), true) => Some(
            graph
                .follow(&stored, starts, &mut found)
                .map_err(unreadable)?,
        ),
        _ => None,
    };
    for (profile, path) in incomplete_units(&stored).map_err(unreadable)? {
        found.limits.insert(ImpactLimit {
            path: Some(path),
            ..limit(profile, ImpactLimitReason::IncompleteTranslationUnit)
        });
    }
    let mut rows: Vec<ImpactRow> = found.rows.into_values().collect();
    let modules = modules.of(&stored, db)?;
    for row in &mut rows {
        row.module = modules.get(&row.path).cloned();
    }
    let breaks = followed.as_mut().map(|followed| {
        for (one, _) in followed.iter_mut() {
            one.module = modules.get(&one.path).cloned();
        }
        followed.iter().map(|(_, why)| why.clone()).collect()
    });
    for one in &mut uncompiled {
        one.module = modules.get(&one.path).cloned();
    }
    let profiles = profiles
        .into_iter()
        .map(|profile| profile.build_profile_id)
        .collect();
    let counts = counts(profiles, &rows, &found.limits);
    let impact = Impact {
        snapshot_id: stored.snapshot_id(),
        base_snapshot_id: None,
        changes: None,
        unfollowed: None,
        rows,
        callers: followed.map(|followed| followed.into_iter().map(|(one, _)| one).collect()),
        uncompiled,
        counts,
        limits: found.limits.into_iter().collect(),
    };
    Ok((impact, breaks.unwrap_or_default()))
}

/// The counts of the rows in each profile.
fn counts(
    profiles: Vec<String>,
    rows: &[ImpactRow],
    limits: &BTreeSet<ImpactLimit>,
) -> Vec<ImpactCounts> {
    profiles
        .into_iter()
        .map(|id| {
            let rows = || rows.iter().filter(|row| row.build_profile_id == id);
            let count = |values: BTreeSet<&String>| values.len() as u64;
            let incomplete = limits.iter().filter(|limit| {
                limit.build_profile_id == id
                    && limit.reason == ImpactLimitReason::IncompleteTranslationUnit
            });
            ImpactCounts {
                functions: count(rows().filter_map(|row| row.entity_id.as_ref()).collect()),
                files: count(rows().map(|row| &row.path).collect()),
                modules: count(rows().filter_map(|row| row.module.as_ref()).collect()),
                // A unit both snapshots have counts once.
                incomplete_translation_units: incomplete
                    .map(|limit| &limit.path)
                    .collect::<BTreeSet<_>>()
                    .len() as u64,
                build_profile_id: id,
            }
        })
        .collect()
}

/// ADR-102: where a name of `functions` (of one name in one file), or `given`, is
/// written and no unit gave it to the compiler. In the order of path and line.
fn functions_written(
    stored: &StoredSnapshot,
    graph: &Graph,
    functions: &[ImpactFunction],
    given: Option<&str>,
) -> Result<Vec<ImpactUncompiled>, Error> {
    let path = functions.first().map(|function| function.path.as_str());
    let names: BTreeSet<&str> = functions
        .iter()
        .flat_map(|one| [&one.name, &one.effective_name])
        .flatten()
        .map(String::as_str)
        .chain(given)
        .collect();
    let mut uncompiled = Vec::new();
    for name in names {
        uncompiled.extend(written(stored, name, path, graph.defining(name))?);
    }
    uncompiled.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
    Ok(uncompiled)
}

/// ADR-102: where `name` is written and no unit gave it to the compiler. A
/// record names no target: for the definition in the file `path`, those in the
/// other files that define the name (`defining`) are left out.
fn written(
    stored: &StoredSnapshot,
    name: &str,
    path: Option<&str>,
    defining: &[String],
) -> Result<Vec<ImpactUncompiled>, Error> {
    Ok(stored
        .uncompiled_named(name)?
        .into_iter()
        .filter(|one| path.is_none_or(|path| path == one.path) || !defining.contains(&one.path))
        .map(|one| {
            let (entity_id, symbol) = one.function.unzip();
            ImpactUncompiled {
                path: one.path,
                line: one.line,
                entity_id,
                symbol: symbol.flatten(),
                macro_name: one.macro_name,
                module: None,
                side: None,
            }
        })
        .collect())
}

/// `[FILE:]NAME`; a name has no `:`.
fn split(given: &str) -> (Option<&str>, &str) {
    match given.rsplit_once(':') {
        Some((path, name)) => (Some(path), name),
        None => (None, given),
    }
}

/// ADR-103: what was looked for, where, and why it may not be there.
fn unknown(kind: &str, given: &str, analyzed: usize) -> Failure {
    let (path, name) = split(given);
    let within = path.map_or_else(String::new, |path| format!(" in `{path}`"));
    Failure::input(
        "unknown_entity",
        format!(
            "the snapshot has no {kind} `{name}`{within} ({analyzed} files analyzed): it is not \
             in the analyzed files, or no build profile compiles it"
        ),
        json!({"entity": kind, "value": given}),
    )
}

fn ambiguous(kind: &str, name: &str, files: &[String]) -> Failure {
    let candidates: Vec<String> = files.iter().map(|file| format!("{file}:{name}")).collect();
    Failure::input(
        "ambiguous_entity",
        format!(
            "{} files define the {kind} `{name}`; give one of: {}",
            files.len(),
            candidates.join(", ")
        ),
        json!({"entity": kind, "value": name, "candidates": candidates}),
    )
}

fn limit(profile: String, reason: ImpactLimitReason) -> ImpactLimit {
    ImpactLimit {
        build_profile_id: profile,
        reason,
        path: None,
        entity_id: None,
        symbol: None,
        variable: None,
        side: None,
    }
}

fn takes_address(usage: VariableUsage) -> bool {
    matches!(usage, VariableUsage::Address | VariableUsage::AddressConst)
}

/// A row's place in the output: (profile, relation, variable, its file, path,
/// function).
type Place = (
    String,
    ImpactRelation,
    Option<String>,
    Option<String>,
    String,
    Option<String>,
);

#[derive(Default)]
struct Found {
    rows: BTreeMap<Place, ImpactRow>,
    limits: BTreeSet<ImpactLimit>,
}

impl Found {
    /// The uses of the variable `name` (`uses`: all of that name), that of the
    /// file `path` if given, else also that of no analyzed file; `files`: the
    /// files that define the name.
    fn variable(
        &mut self,
        stored: &StoredSnapshot,
        path: Option<String>,
        name: &str,
        uses: Vec<ImpactUse>,
        files: &[String],
    ) -> Result<(), Error> {
        for profile in stored.profiles()? {
            for file in files
                .iter()
                .filter(|file| path.as_ref().is_none_or(|p| p == *file))
            {
                self.copied(stored, &profile.build_profile_id, name, file)?;
            }
        }
        for one in uses {
            let named = match one.target_kind {
                SymbolTargetKind::Ambiguous => {
                    let profile = one.build_profile_id;
                    if may_be_ambiguous(stored, &profile, path.as_deref(), name)? {
                        self.ambiguous(profile, name.to_owned());
                    }
                    continue;
                }
                SymbolTargetKind::File => path.is_none() || one.target == path,
                SymbolTargetKind::External => path.is_none(),
            };
            if named {
                self.used(one, None);
            }
        }
        Ok(())
    }

    /// The callers of `functions` (of one name in one file) and the others that
    /// use the variables they write.
    fn function(
        &mut self,
        stored: &StoredSnapshot,
        graph: &Graph,
        functions: &[ImpactFunction],
    ) -> Result<(), Error> {
        // By profile and variable: how the functions use it.
        let mut changed: BTreeMap<(String, Variable), BTreeSet<VariableUsage>> = BTreeMap::new();
        for function in functions {
            for (profile, caller) in graph.callers_of(&function.id) {
                self.add(ImpactRow {
                    build_profile_id: profile.to_owned(),
                    relation: ImpactRelation::Caller,
                    path: caller.path.clone(),
                    entity_id: Some(caller.id.clone()),
                    symbol: caller.name.clone(),
                    module: None,
                    variable: None,
                    variable_path: None,
                    usages: None,
                    uses: None,
                    changed_usages: None,
                    changed: None,
                    sides: None,
                });
            }
            graph.breaks(function, None, &mut self.limits);
            for one in stored.uses_by(function)? {
                let variable = (one.variable, one.target);
                if one.target_kind == SymbolTargetKind::Ambiguous {
                    if writes(one.usage) {
                        self.ambiguous(one.build_profile_id, variable.0);
                    }
                } else {
                    changed
                        .entry((one.build_profile_id, variable))
                        .or_default()
                        .insert(one.usage);
                }
            }
        }
        changed.retain(|_, usages| usages.iter().any(|&usage| writes(usage)));
        let own: BTreeSet<&String> = functions.iter().map(|function| &function.id).collect();
        let names: BTreeSet<&String> = changed.keys().map(|(_, (name, _))| name).collect();
        for name in names {
            for one in stored.uses_named(name)? {
                let written = |one: &ImpactUse| {
                    let variable = (one.variable.clone(), one.target.clone());
                    changed.get(&(one.build_profile_id.clone(), variable))
                };
                if one.target_kind == SymbolTargetKind::Ambiguous {
                    // It may be one the functions write, in this profile.
                    for (profile, (written, path)) in changed.keys() {
                        if *profile == one.build_profile_id
                            && written == name
                            && may_be_ambiguous(stored, profile, path.as_deref(), name)?
                        {
                            self.ambiguous(profile.clone(), name.clone());
                        }
                    }
                } else if let Some(changed) = written(&one) {
                    if one
                        .function
                        .as_ref()
                        .is_some_and(|(id, _)| own.contains(id))
                    {
                        self.address(&one);
                    } else {
                        self.used(one, Some(changed));
                    }
                }
            }
        }
        // A function that only writes the variable does not see the change.
        self.rows.retain(|_, row| {
            row.usages
                .as_ref()
                .is_none_or(|usages| usages.iter().any(|usage| *usage != VariableUsage::Write))
        });
        for (profile, (name, path)) in changed.keys() {
            if let Some(path) = path {
                self.copied(stored, profile, name, path)?;
            }
        }
        Ok(())
    }

    /// `one` is a use of a variable the change reaches.
    fn used(&mut self, one: ImpactUse, changed: Option<&BTreeSet<VariableUsage>>) {
        self.address(&one);
        let (entity_id, symbol) = one.function.unzip();
        let row = self.add(ImpactRow {
            build_profile_id: one.build_profile_id,
            relation: ImpactRelation::Variable,
            path: one.path,
            entity_id,
            symbol: symbol.flatten(),
            module: None,
            variable: Some(one.variable),
            variable_path: one.target,
            usages: Some(Vec::new()),
            uses: Some(Vec::new()),
            changed_usages: changed.map(|usages| usages.iter().copied().collect()),
            changed: None,
            sides: None,
        });
        let usages = row.usages.as_mut().expect("a use has usages");
        if let Err(at) = usages.binary_search(&one.usage) {
            usages.insert(at, one.usage);
        }
        let uses = row.uses.as_mut().expect("a use has places");
        uses.extend(one.positions.into_iter().map(|at| ImpactPosition {
            path: at.path,
            line: at.line,
            usage: one.usage,
            macro_name: at.macro_name,
        }));
        uses.sort_unstable();
    }

    fn add(&mut self, row: ImpactRow) -> &mut ImpactRow {
        let place = (
            row.build_profile_id.clone(),
            row.relation,
            row.variable.clone(),
            row.variable_path.clone(),
            row.path.clone(),
            row.entity_id.clone(),
        );
        self.rows.entry(place).or_insert(row)
    }

    fn address(&mut self, one: &ImpactUse) {
        if takes_address(one.usage) {
            let (entity_id, symbol) = one.function.clone().unzip();
            self.limits.insert(ImpactLimit {
                path: Some(one.path.clone()),
                entity_id,
                symbol: symbol.flatten(),
                variable: Some(one.variable.clone()),
                ..limit(
                    one.build_profile_id.clone(),
                    ImpactLimitReason::AddressTaken,
                )
            });
        }
    }

    fn ambiguous(&mut self, profile: String, name: String) {
        self.limits.insert(ImpactLimit {
            symbol: Some(name),
            ..limit(profile, ImpactLimitReason::AmbiguousName)
        });
    }

    fn copied(
        &mut self,
        stored: &StoredSnapshot,
        profile: &str,
        name: &str,
        path: &str,
    ) -> Result<(), Error> {
        let variable = stored.variable_in(profile, path, name)?;
        if variable.is_some_and(|one| one.copied != Some(false)) {
            self.limits.insert(ImpactLimit {
                path: Some(path.to_owned()),
                variable: Some(name.to_owned()),
                ..limit(profile.to_owned(), ImpactLimitReason::CopiedVariable)
            });
        }
        Ok(())
    }
}

/// Whether an `ambiguous` reference may mean the variable `name` of `path`:
/// it names one with external linkage.
fn may_be_ambiguous(
    stored: &StoredSnapshot,
    profile: &str,
    path: Option<&str>,
    name: &str,
) -> Result<bool, Error> {
    let Some(path) = path else { return Ok(true) };
    let variable = stored.variable_in(profile, path, name)?;
    Ok(variable.is_some_and(|one| one.internal_linkage != Some(true)))
}

/// Whether what uses the variable this way may change its value.
fn writes(usage: VariableUsage) -> bool {
    usage.writes() || usage == VariableUsage::Address
}

/// The rows as JSON values, for CSV and HTML.
pub(crate) fn each_row<E>(
    impact: &Impact,
    mut visit: impl FnMut(&Value) -> Result<(), E>,
) -> Result<(), Stop<E>> {
    for row in &impact.rows {
        let row = serde_json::to_value(row).map_err(Stop::read)?;
        visit(&row).map_err(Stop::Visit)?;
    }
    Ok(())
}

/// The rows for HTML: a use on a line of its own (ADR-109).
pub(crate) fn each_html_row<E>(
    impact: &Impact,
    mut visit: impl FnMut(&Value) -> Result<(), E>,
) -> Result<(), Stop<E>> {
    let mut rows = impact.rows.iter();
    each_row(impact, |row| {
        let uses = rows.next().and_then(|row| row.uses.as_ref());
        let lines = uses.map(|uses| uses.iter().map(use_text).collect::<Vec<_>>());
        let mut row = row.clone();
        row["uses"] = json!(lines);
        visit(&row)
    })
}

/// A use as text: `PATH:LINE: USAGE`, then the macro written there, if any.
fn use_text(one: &ImpactPosition) -> String {
    let usage = serde_json::to_value(one.usage).expect("a usage serializes");
    let text = format!(
        "{}:{}: {}",
        one.path,
        one.line,
        usage.as_str().expect("a usage is a string")
    );
    through(text, &one.macro_name)
}

/// The text of a place with the macro written there, if any.
fn through(mut text: String, macro_name: &Option<String>) -> String {
    if let Some(name) = macro_name {
        text.push_str(&format!(" ({name})"));
    }
    text
}

/// The keys of a row in order.
pub(crate) fn columns() -> Vec<Column> {
    keys(&[
        &["build_profile_id"],
        &["changed", "entity"],
        &["changed", "entity_id"],
        &["changed", "path"],
        &["changed", "symbol"],
        &["changed_usages"],
        &["entity_id"],
        &["module"],
        &["path"],
        &["relation"],
        &["sides"],
        &["symbol"],
        &["usages"],
        &["uses"],
        &["variable"],
        &["variable_path"],
    ])
}

/// A value of a tag enum as its text.
fn tag_of(value: impl serde::Serialize) -> String {
    serde_json::to_value(value)
        .expect("a tag serializes")
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// A limit as text: the reason and what it is about.
fn limit_text(limit: &ImpactLimit) -> String {
    let tag = serde_json::to_value(limit.reason).expect("a reason serializes");
    let mut text = format!(
        "{} in build profile {}",
        tag.as_str().expect("a reason is a string"),
        limit.build_profile_id
    );
    if let Some(side) = limit.side {
        text.push_str(&format!(" of the {} snapshot", tag_of(side)));
    }
    for (what, value) in [
        ("path", &limit.path),
        ("function", &limit.symbol),
        ("variable", &limit.variable),
    ] {
        if let Some(value) = value {
            text.push_str(&format!(", {what} {value}"));
        }
    }
    text
}

/// The limits, and how many names the compiler never saw (ADR-102), as the
/// warnings of `--format csv`, on stderr.
pub(crate) fn stderr_warnings(impact: &Impact) -> Vec<String> {
    let uncompiled = (!impact.uncompiled.is_empty()).then(|| {
        format!(
            "uncompiled: {} places with the name, or a macro that leads to it, that no \
             build profile compiles \
             (listed in the JSON and HTML output)",
            impact.uncompiled.len()
        )
    });
    let based = impact.changes.as_ref().map(|changes| {
        format!(
            "changes: {}, unfollowed: {} (listed in the JSON and HTML output)",
            changes.len(),
            impact.unfollowed.as_ref().map_or(0, Vec::len)
        )
    });
    based
        .into_iter()
        .chain(impact.limits.iter().map(limit_text))
        .chain(uncompiled)
        .collect()
}

/// The document around the table of `--format html` (ADR-048).
pub(crate) fn html_document(impact: &Impact, breaks: &[Vec<String>]) -> crate::html::Document {
    let cell = |value: &Option<String>| value.clone().unwrap_or_default();
    let mut document = crate::html::Document {
        command: "lcm impact",
        rows_title: None,
        summary: vec![
            ("Snapshot", impact.snapshot_id.to_string()),
            ("Tool version", env!("CARGO_PKG_VERSION").to_owned()),
        ],
        warnings: Vec::new(),
        before: Vec::new(),
        sections: vec![
            crate::html::Section {
                id: "uncompiled",
                title: "Written where no build profile compiles it",
                header: vec!["path", "line", "entity_id", "symbol", "module"],
                rows: impact
                    .uncompiled
                    .iter()
                    .map(|one| {
                        crate::html::texts([
                            one.path.clone(),
                            through(one.line.to_string(), &one.macro_name),
                            cell(&one.entity_id),
                            cell(&one.symbol),
                            cell(&one.module),
                        ])
                    })
                    .collect(),
            },
            crate::html::Section {
                id: "counts",
                title: "Counts",
                header: vec![
                    "build_profile_id",
                    "functions",
                    "files",
                    "modules",
                    "incomplete_translation_units",
                ],
                rows: impact
                    .counts
                    .iter()
                    .map(|one| {
                        crate::html::texts([
                            one.build_profile_id.clone(),
                            one.functions.to_string(),
                            one.files.to_string(),
                            one.modules.to_string(),
                            one.incomplete_translation_units.to_string(),
                        ])
                    })
                    .collect(),
            },
            crate::html::Section {
                id: "limits",
                title: "Limits",
                header: vec![
                    "build_profile_id",
                    "reason",
                    "path",
                    "entity_id",
                    "symbol",
                    "variable",
                ],
                rows: impact
                    .limits
                    .iter()
                    .map(|one| {
                        crate::html::texts([
                            one.build_profile_id.clone(),
                            tag_of(one.reason),
                            cell(&one.path),
                            cell(&one.entity_id),
                            cell(&one.symbol),
                            cell(&one.variable),
                        ])
                    })
                    .collect(),
            },
        ],
    };
    if let (Some(changes), Some(unfollowed)) = (&impact.changes, &impact.unfollowed) {
        base::sections(&mut document, impact, changes, unfollowed);
    }
    if let Some(followed) = &impact.callers {
        document
            .sections
            .insert(0, callers::section(followed, breaks));
    }
    document
}
