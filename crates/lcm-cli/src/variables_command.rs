//! `lcm variables` (ADR-086): the file-scope variables of a stored snapshot by
//! the work it takes to have fewer of them. The analysis is not run again.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use lcm_core::{
    CallTargetKind, FileSnapshot, FunctionSnapshot, GroupLevel, IsrLimit, IsrLimitReason,
    MetricValue, RemovedVariable, SymbolTargetKind, UnavailableReason, VariableCount,
    VariableDeclaration, VariableGroup, VariableGroupKind, VariableGroupMember, VariableKind,
    VariableReason, VariableRow, VariableSnapshot, VariableStatus, VariableUsage, Variables,
    unusable_entries,
};
use lcm_storage::StoredSnapshot;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::compare::unreadable;
use crate::csv::{Column, keys};
use crate::failure::Failure;
use crate::html::{Cell, Section, texts};
use crate::report::Modules;
use crate::rows::Stop;
use crate::symbol_deps::VARIABLE_METRICS;

/// Said wherever a person reads the classes.
const NOTE: &str = "The kinds are candidates, not proof that a change is safe: uses from \
                    assembly, linker scripts and build profiles that were not analyzed are \
                    not seen.";

/// The value of `--kind`.
pub(crate) fn kind(given: &str) -> Result<VariableKind, String> {
    serde_json::from_value(Value::from(given)).map_err(|err| err.to_string())
}

/// A variable: (path, name).
type Key = (String, String);

pub(crate) fn prepare(
    db: &Path,
    snapshot: Option<i64>,
    base: Option<i64>,
    allow_incompatible: bool,
    config: Option<&Path>,
    kinds: &[VariableKind],
) -> Result<Variables, Failure> {
    let unread = |err| unreadable(db, err);
    let modules = Modules::load(config)?;
    let head = StoredSnapshot::open(db, snapshot).map_err(unread)?;
    let base = base
        .map(|id| StoredSnapshot::open(db, Some(id)))
        .transpose()
        .map_err(unread)?;
    for stored in base.iter().chain([&head]) {
        if stored.profiles().map_err(unread)?.is_empty() {
            return Err(Failure::build_profile_required(
                stored.snapshot_id(),
                "variable uses and calls",
            ));
        }
    }
    let incompatibilities = match &base {
        Some(base) => lcm_diff::incompatibilities(
            (
                base.schema_version().map_err(unread)?,
                &base.formula_versions().map_err(unread)?,
            ),
            (
                head.schema_version().map_err(unread)?,
                &head.formula_versions().map_err(unread)?,
            ),
            &VARIABLE_METRICS.map(str::to_owned),
        ),
        None => Vec::new(),
    };
    if let Some(base) = &base
        && !incompatibilities.is_empty()
        && !allow_incompatible
    {
        return Err(Failure::base_mismatch(
            base.snapshot_id(),
            head.snapshot_id(),
            &incompatibilities,
        ));
    }
    let Classified {
        mut rows,
        external_names,
        isr_limits,
    } = classify(&head, db, &modules)?;
    let mut base_rows = match &base {
        Some(base) => Some(classify(base, db, &modules)?.rows),
        None => None,
    };
    let counts = counts(&rows, base_rows.as_deref(), !modules.is_empty());
    let removed = base_rows
        .as_mut()
        .map(|base_rows| compare(&mut rows, base_rows));
    let groups = groups(&rows);
    if !kinds.is_empty() {
        rows.retain(|row| kinds.contains(&row.kind));
    }
    rows.sort_by(|a, b| {
        let place = |row: &VariableRow| {
            Reverse((row.writer_files.len(), row.files.len(), row.function_count))
        };
        place(a)
            .cmp(&place(b))
            .then_with(|| (&a.path, &a.symbol).cmp(&(&b.path, &b.symbol)))
    });
    Ok(Variables {
        snapshot_id: head.snapshot_id(),
        base_snapshot_id: base.as_ref().map(StoredSnapshot::snapshot_id),
        incompatibilities,
        build_profile_ids: head
            .profiles()
            .map_err(unread)?
            .into_iter()
            .map(|profile| profile.build_profile_id)
            .collect(),
        rows,
        counts,
        groups,
        external_names,
        removed,
        isr_limits,
    })
}

/// How the code of every profile that compiles a variable uses it.
#[derive(Default)]
struct Uses {
    files: BTreeSet<String>,
    writer_files: BTreeSet<String>,
    /// (profile, function).
    functions: BTreeSet<(String, String)>,
    initializer: bool,
    usages: BTreeSet<VariableUsage>,
}

/// What one snapshot says of its variables.
struct Classified {
    /// By path and name.
    rows: Vec<VariableRow>,
    /// How many names have a use that no definition of its profile was found for.
    external_names: u64,
    isr_limits: Vec<IsrLimit>,
}

fn classify(stored: &StoredSnapshot, db: &Path, modules: &Modules) -> Result<Classified, Failure> {
    let unread = |err| unreadable(db, err);
    let modules = modules.of(stored, db)?;
    let mut graphs: BTreeMap<String, CallGraph> = BTreeMap::new();
    let mut uses: HashMap<Key, Uses> = HashMap::new();
    let mut external = BTreeSet::new();
    // ADR-102: by name, the files with it where no unit gave it to the compiler.
    let mut uncompiled: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut declared = Declared::default();
    let mut variables = Vec::new();
    for (path, ordinal) in stored.files_by_path().map_err(unread)? {
        let file = stored.read_file(ordinal).map_err(unread)?;
        observe_calls(&mut graphs, &path, &file);
        for one in file.variable_references {
            let target = match (one.target_kind, one.target) {
                (SymbolTargetKind::File, Some(target)) => target,
                (SymbolTargetKind::External, _) => {
                    external.insert(one.name);
                    continue;
                }
                // The variables' values say it (`ambiguous_definition`).
                _ => continue,
            };
            let uses = uses.entry((target, one.name)).or_default();
            uses.files.insert(path.clone());
            if one.usage.writes() {
                uses.writer_files.insert(path.clone());
            }
            match one.function_id {
                Some(id) => {
                    uses.functions.insert((one.build_profile_id, id));
                }
                None => uses.initializer = true,
            }
            uses.usages.insert(one.usage);
        }
        for one in file.variable_declarations {
            declared.observe(&path, one);
        }
        for one in file.uncompiled {
            uncompiled.entry(one.name).or_default().insert(path.clone());
        }
        variables.extend(file.variables.into_iter().map(|one| (path.clone(), one)));
    }
    for (profile, path) in stored.partial_units().map_err(unread)? {
        graphs.entry(profile).or_default().incomplete(path);
    }
    // ADR-091: a database entry that could not be analyzed is such a unit too.
    let diagnostics = stored.snapshot_diagnostics().map_err(unread)?;
    for (profile, entry) in unusable_entries(&diagnostics) {
        let graph = graphs.entry(profile.to_owned()).or_default();
        graph.incomplete(entry.path.clone());
    }
    let mut sides: BTreeMap<String, Sides> = BTreeMap::new();
    let mut isr_limits = BTreeSet::new();
    for profile in stored.profiles().map_err(unread)? {
        let id = profile.build_profile_id;
        let (found, limits) = graphs.remove(&id).unwrap_or_default().sides(&id);
        isr_limits.extend(limits);
        if let Some(found) = found {
            sides.insert(id, found);
        }
    }
    // Only the names of variables are looked up, each without the files that
    // define a variable of the name themselves.
    let mut defining: HashMap<String, BTreeSet<String>> = HashMap::new();
    for (path, variable) in &variables {
        if uncompiled.contains_key(&variable.name) {
            let files = defining.entry(variable.name.clone()).or_default();
            files.insert(path.clone());
        }
    }
    let uncompiled_files = |path: &String, name: &String| -> Vec<String> {
        let others = defining.get(name);
        uncompiled
            .get(name)
            .into_iter()
            .flatten()
            .filter(|file| *file == path || !others.is_some_and(|others| others.contains(*file)))
            .cloned()
            .collect()
    };
    let mut rows: Vec<VariableRow> = variables
        .into_iter()
        .map(|(path, variable)| {
            let uses = uses
                .remove(&(path.clone(), variable.name.clone()))
                .unwrap_or_default();
            let facts = Facts::of(&variable);
            let (kind, reasons) = facts.kind(&uses);
            let functions: BTreeSet<&String> = uses.functions.iter().map(|(_, id)| id).collect();
            VariableRow {
                line: variable.position[0],
                macro_name: variable
                    .profiles
                    .iter()
                    .find_map(|one| one.macro_name.clone()),
                module: modules.get(&path).cloned(),
                declared_files: declared.files(&path, &variable),
                uncompiled_files: uncompiled_files(&path, &variable.name),
                path,
                kind,
                reasons,
                internal_linkage: facts.internal_linkage,
                volatile: facts.volatile,
                isr_shared: isr_shared(&variable, &facts, &uses, &sides),
                // A group is what is changed together; these need no change.
                group: (!uses.files.is_empty()
                    && !matches!(kind, VariableKind::Constant | VariableKind::FilePrivate))
                .then(|| group_id(&uses.files)),
                function_count: functions.len() as u64,
                writer_files: uses.writer_files.into_iter().collect(),
                files: uses.files.into_iter().collect(),
                status: None,
                base_kind: None,
                entity_id: variable.id,
                symbol: variable.name,
            }
        })
        .collect();
    rows.sort_by(|a, b| (&a.path, &a.symbol).cmp(&(&b.path, &b.symbol)));
    Ok(Classified {
        rows,
        external_names: external.len() as u64,
        isr_limits: isr_limits.into_iter().collect(),
    })
}

/// ADR-105: the files with a declaration that is no definition, per profile.
#[derive(Default)]
struct Declared {
    /// By profile and variable.
    of: HashMap<(String, Key), BTreeSet<String>>,
    /// By profile and name: those that may be of any of several variables.
    ambiguous: HashMap<(String, String), BTreeSet<String>>,
}

impl Declared {
    /// The file `path` has the declaration `one`.
    fn observe(&mut self, path: &str, one: VariableDeclaration) {
        let files = match (one.target_kind, one.target) {
            (SymbolTargetKind::File, Some(target)) => self
                .of
                .entry((one.build_profile_id, (target, one.name)))
                .or_default(),
            (SymbolTargetKind::Ambiguous, _) => self
                .ambiguous
                .entry((one.build_profile_id, one.name))
                .or_default(),
            _ => return,
        };
        files.insert(path.to_owned());
    }

    /// The files that declare the variable `variable` of the file `path`;
    /// `None` when another file has a declaration that may be of it.
    fn files(&self, path: &str, variable: &VariableSnapshot) -> Option<Vec<String>> {
        let mut files = BTreeSet::new();
        for profile in &variable.profiles {
            if profile.internal_linkage == Some(true) {
                continue;
            }
            let id = &profile.build_profile_id;
            let variable = (path.to_owned(), variable.name.clone());
            let ambiguous = self.ambiguous.get(&(id.clone(), variable.1.clone()));
            let of = self.of.get(&(id.clone(), variable));
            if let Some(ambiguous) = ambiguous
                && !of.is_some_and(|of| ambiguous.is_subset(of))
            {
                return None;
            }
            files.extend(of.into_iter().flatten().cloned());
        }
        Some(files.into_iter().collect())
    }
}

/// The ID of a group: 12 digits of the SHA-256 of the paths as compact JSON.
fn group_id(files: &BTreeSet<String>) -> String {
    let files = serde_json::to_vec(files).expect("paths serialize");
    let mut id = format!("{:x}", Sha256::digest(files));
    id.truncate(12);
    id
}

/// What the profiles that compile a variable say of it, together.
struct Facts {
    constant: bool,
    volatile: Option<bool>,
    /// `None`: the profiles differ, or one does not tell.
    internal_linkage: Option<bool>,
    /// The reasons of `undetermined`.
    reasons: BTreeSet<VariableReason>,
    /// Every profile's uses are of one and the same object.
    one_object: bool,
    /// The profiles that compile the file and failed to give the definition.
    withheld: Vec<String>,
}

impl Facts {
    fn of(variable: &VariableSnapshot) -> Self {
        let mut reasons = BTreeSet::new();
        let mut withheld = Vec::new();
        // The three values of a profile have one availability.
        for value in &variable.values {
            if value.metric_id != VARIABLE_METRICS[0] {
                continue;
            }
            let profile = value.build_profile_id.as_deref().unwrap_or_default();
            match missing(value) {
                None => {}
                Some(UnavailableReason::AmbiguousDefinition) => {
                    reasons.insert(VariableReason::AmbiguousDefinition);
                }
                // A property the units differ in is null; see below.
                Some(UnavailableReason::TranslationUnitDependent) => {}
                Some(_) => {
                    reasons.insert(VariableReason::IncompleteSymbolReferences);
                }
            }
            let defined = variable
                .profiles
                .iter()
                .any(|one| one.build_profile_id == profile);
            if missing(value).is_some() && !defined {
                withheld.push(profile.to_owned());
            }
        }
        let known = withheld.is_empty();
        let profiles = &variable.profiles;
        if profiles.iter().any(|one| one.kept == Some(true)) {
            reasons.insert(VariableReason::Kept);
        }
        if profiles.iter().any(|one| one.copied == Some(true)) {
            reasons.insert(VariableReason::Copied);
        }
        if profiles.iter().any(|one| {
            [
                one.internal_linkage,
                one.is_const,
                one.is_volatile,
                one.kept,
            ]
            .contains(&None)
        }) {
            reasons.insert(VariableReason::TranslationUnitDependent);
        }
        let internal: BTreeSet<Option<bool>> =
            profiles.iter().map(|one| one.internal_linkage).collect();
        Self {
            constant: known && profiles.iter().all(|one| one.is_const == Some(true)),
            volatile: if profiles.iter().any(|one| one.is_volatile == Some(true)) {
                Some(true)
            } else if known && profiles.iter().all(|one| one.is_volatile == Some(false)) {
                Some(false)
            } else {
                None
            },
            internal_linkage: internal
                .first()
                .copied()
                .flatten()
                .filter(|_| known && internal.len() == 1),
            one_object: !reasons.contains(&VariableReason::AmbiguousDefinition)
                && profiles.iter().all(|one| one.copied == Some(false)),
            reasons,
            withheld,
        }
    }

    /// The first class of ADR-086 the variable is in, and the reasons.
    fn kind(&self, uses: &Uses) -> (VariableKind, Vec<VariableReason>) {
        let used = |usage| uses.usages.contains(&usage);
        let volatile = self.volatile == Some(true);
        let address = used(VariableUsage::Address);
        let written = !uses.writer_files.is_empty();
        let kind = if self.constant {
            VariableKind::Constant
        } else if uses.writer_files.len() >= 2 && self.one_object {
            VariableKind::MultipleWriterFiles
        } else if !self.reasons.is_empty() {
            return (
                VariableKind::Undetermined,
                self.reasons.iter().copied().collect(),
            );
        } else if uses.usages.is_empty() {
            VariableKind::Unreferenced
        } else if !written && !address && !volatile {
            VariableKind::NeverWritten
        } else if uses.usages.iter().all(|one| *one == VariableUsage::Write) && !volatile {
            VariableKind::NeverRead
        } else if uses.single_function() {
            VariableKind::SingleFunction
        } else if self.internal_linkage == Some(true) {
            VariableKind::FilePrivate
        } else if uses.files.len() == 1 {
            VariableKind::SingleFile
        } else if uses.writer_files.len() == 1 && !address {
            VariableKind::SingleWriterFile
        } else {
            let reasons = [
                (address, VariableReason::Address),
                (volatile && !written, VariableReason::VolatileWithoutWrite),
            ];
            return (
                VariableKind::WriterUnknown,
                reasons
                    .into_iter()
                    .filter_map(|(found, reason)| found.then_some(reason))
                    .collect(),
            );
        };
        (kind, Vec::new())
    }
}

impl Uses {
    fn single_function(&self) -> bool {
        let mut functions = self.functions.iter().map(|(_, id)| id);
        let first = functions.next();
        !self.initializer && first.is_some_and(|first| functions.all(|id| id == first))
    }
}

/// Why a profile that compiles the value's entity has no value of it; `None`
/// where it has one or does not compile it.
fn missing(value: &MetricValue) -> Option<UnavailableReason> {
    value.unavailable_reason.filter(|reason| {
        !matches!(
            reason,
            UnavailableReason::NotApplicable | UnavailableReason::MissingBuildProfile
        )
    })
}

/// The calls of one profile and its interrupt handlers (ADR-046, ADR-068).
#[derive(Default)]
struct CallGraph {
    numbers: HashMap<String, usize>,
    calls: Vec<Vec<usize>>,
    handlers: Vec<usize>,
    /// The functions with a call whose target is not known: by function and
    /// reason, where it is.
    open: BTreeMap<(usize, IsrLimitReason), Thing>,
    /// Why a function may be a handler, or a call or a use may be missed: the
    /// reason and the file.
    missed: BTreeSet<(IsrLimitReason, String)>,
}

/// A function as an item of `isr_limits`.
struct Thing {
    path: String,
    entity_id: String,
    symbol: Option<String>,
}

/// An item of `isr_limits` that is about a file or about nothing.
fn limit(build_profile_id: String, reason: IsrLimitReason, path: Option<String>) -> IsrLimit {
    IsrLimit {
        build_profile_id,
        reason,
        path,
        entity_id: None,
        symbol: None,
    }
}

/// The functions an interrupt handler reaches (it included), and the others with
/// those they reach. A function may be on both sides.
struct Sides {
    interrupt: BTreeSet<String>,
    normal: BTreeSet<String>,
    /// The interrupt side or the uses may be missing something.
    incomplete: bool,
}

/// Record what `file` says of the calls of every profile.
fn observe_calls(graphs: &mut BTreeMap<String, CallGraph>, path: &str, file: &FileSnapshot) {
    for value in &file.values {
        // ADR-068: unknown when a function of the file may be a handler.
        if value.metric_id == "ISR_COUNT"
            && missing(value).is_some()
            && let Some(profile) = &value.build_profile_id
        {
            let missed = (IsrLimitReason::UndecidedHandler, path.to_owned());
            graphs
                .entry(profile.clone())
                .or_default()
                .missed
                .insert(missed);
        }
    }
    for function in &file.functions {
        for one in &function.isr_evidence {
            let graph = graphs.entry(one.build_profile_id.clone()).or_default();
            let number = graph.number(&function.id);
            graph.handlers.push(number);
        }
        for call in &function.calls {
            let graph = graphs.entry(call.build_profile_id.clone()).or_default();
            let from = graph.number(&function.id);
            match (call.target_kind, &call.target) {
                (CallTargetKind::Function, Some(target)) => {
                    let to = graph.number(target);
                    graph.calls[from].push(to);
                }
                (CallTargetKind::Ambiguous, _) => {
                    graph.open(from, IsrLimitReason::AmbiguousCall, path, function);
                }
                (CallTargetKind::Indirect, _) => {
                    graph.open(from, IsrLimitReason::IndirectCall, path, function);
                }
                _ => {}
            }
        }
    }
    // A function that neither calls nor is called is on the normal side.
    for one in &file.variable_references {
        if let Some(id) = &one.function_id {
            let graph = graphs.entry(one.build_profile_id.clone()).or_default();
            graph.number(id);
        }
    }
}

impl CallGraph {
    fn number(&mut self, id: &str) -> usize {
        if let Some(&number) = self.numbers.get(id) {
            return number;
        }
        let number = self.calls.len();
        self.numbers.insert(id.to_owned(), number);
        self.calls.push(Vec::new());
        number
    }

    fn open(
        &mut self,
        from: usize,
        reason: IsrLimitReason,
        path: &str,
        function: &FunctionSnapshot,
    ) {
        self.open.entry((from, reason)).or_insert_with(|| Thing {
            path: path.to_owned(),
            entity_id: function.id.clone(),
            symbol: function.name.clone(),
        });
    }

    fn incomplete(&mut self, path: String) {
        self.missed
            .insert((IsrLimitReason::IncompleteTranslationUnit, path));
    }

    /// Which functions `from` reach, themselves included.
    fn reached(&self, mut from: Vec<usize>) -> Vec<bool> {
        let mut reached = vec![false; self.calls.len()];
        while let Some(one) = from.pop() {
            if !std::mem::replace(&mut reached[one], true) {
                from.extend(&self.calls[one]);
            }
        }
        reached
    }

    /// The sides of `profile` (`None`: it has no interrupt handler) and why its
    /// sharing may not be told.
    fn sides(self, profile: &str) -> (Option<Sides>, Vec<IsrLimit>) {
        let interrupt = self.reached(self.handlers.clone());
        // The functions of the two sides, of a profile with a handler.
        let found = (!self.handlers.is_empty()).then(|| {
            let others = (0..interrupt.len())
                .filter(|&one| !interrupt[one])
                .collect();
            let normal = self.reached(others);
            let ids = |side: &[bool]| {
                self.numbers
                    .iter()
                    .filter(|(_, number)| side[**number])
                    .map(|(id, _)| id.clone())
                    .collect()
            };
            (ids(&interrupt), ids(&normal))
        });
        let missed = self
            .missed
            .into_iter()
            .map(|(reason, path)| limit(profile.to_owned(), reason, Some(path)));
        // Only a call of the interrupt side may hide a part of it.
        let open = self
            .open
            .into_iter()
            .filter(|((from, _), _)| interrupt[*from])
            .map(|((_, reason), thing)| IsrLimit {
                entity_id: Some(thing.entity_id),
                symbol: thing.symbol,
                ..limit(profile.to_owned(), reason, Some(thing.path))
            });
        let mut limits: Vec<IsrLimit> = missed.chain(open).collect();
        let sides = found.map(|(interrupt, normal)| Sides {
            incomplete: !limits.is_empty(),
            interrupt,
            normal,
        });
        if sides.is_none() {
            let none = IsrLimitReason::NoInterruptHandler;
            limits.push(limit(profile.to_owned(), none, None));
        }
        (sides, limits)
    }
}

/// Whether functions of both sides were found to use the variable in a profile.
fn isr_shared(
    variable: &VariableSnapshot,
    facts: &Facts,
    uses: &Uses,
    sides: &BTreeMap<String, Sides>,
) -> Option<bool> {
    if facts.constant {
        return Some(false);
    }
    // By profile that compiles the variable and has a handler.
    let mut found = Vec::new();
    for profile in &facts.withheld {
        if sides.contains_key(profile) {
            found.push(None);
        }
    }
    for one in &variable.profiles {
        let profile = &one.build_profile_id;
        let Some(sides) = sides.get(profile) else {
            continue;
        };
        let on = |side: &BTreeSet<String>| {
            uses.functions
                .iter()
                .any(|(used_in, id)| used_in == profile && side.contains(id))
        };
        let both = on(&sides.interrupt) && on(&sides.normal);
        let ambiguous = variable.values.iter().any(|value| {
            value.build_profile_id.as_ref() == Some(profile)
                && value.unavailable_reason == Some(UnavailableReason::AmbiguousDefinition)
        });
        found.push(match (one.is_const, both) {
            (Some(true), _) => Some(false),
            // Of one object only, and one that may change.
            (Some(false), true) if one.copied == Some(false) => Some(true),
            (_, true) => None,
            (_, false) if sides.incomplete || ambiguous => None,
            (_, false) => Some(false),
        });
    }
    if found.contains(&Some(true)) {
        Some(true)
    } else if found.is_empty() || found.contains(&None) {
        None
    } else {
        Some(false)
    }
}

/// The variables of each kind, of the snapshot and of each module.
fn counts(
    rows: &[VariableRow],
    base: Option<&[VariableRow]>,
    by_module: bool,
) -> Vec<VariableCount> {
    // By (of a module, module, kind): (variables, shared) of the head and the base.
    type Place = (bool, Option<String>, VariableKind);
    let mut found: BTreeMap<Place, [(u64, u64); 2]> = BTreeMap::new();
    for (at, rows) in [rows, base.unwrap_or_default()].into_iter().enumerate() {
        for row in rows {
            let all = (false, None, row.kind);
            let module = by_module.then(|| (true, row.module.clone(), row.kind));
            for place in std::iter::once(all).chain(module) {
                let (variables, shared) = &mut found.entry(place).or_default()[at];
                *variables += 1;
                *shared += u64::from(row.isr_shared == Some(true));
            }
        }
    }
    found
        .into_iter()
        .map(
            |((of_module, module, kind), [head, before])| VariableCount {
                level: if of_module {
                    GroupLevel::Module
                } else {
                    GroupLevel::Repository
                },
                module,
                kind,
                variables: head.0,
                isr_shared: head.1,
                base_variables: base.map(|_| before.0),
                base_isr_shared: base.map(|_| before.1),
            },
        )
        .collect()
}

/// Say how each row differs from the base; the variables only the base has.
fn compare(rows: &mut [VariableRow], base: &mut Vec<VariableRow>) -> Vec<RemovedVariable> {
    let mut before: BTreeMap<Key, VariableRow> = base
        .drain(..)
        .map(|row| ((row.path.clone(), row.symbol.clone()), row))
        .collect();
    for row in rows {
        let old = before.remove(&(row.path.clone(), row.symbol.clone()));
        row.status = Some(match old {
            None => VariableStatus::New,
            Some(old) if old.kind == row.kind => VariableStatus::Existing,
            Some(old) => {
                row.base_kind = Some(old.kind);
                VariableStatus::Changed
            }
        });
    }
    before
        .into_values()
        .map(|row| RemovedVariable {
            path: row.path,
            entity_id: row.entity_id,
            symbol: row.symbol,
            module: row.module,
            kind: row.kind,
        })
        .collect()
}

/// The groups of the variables with the same files, the largest first; `rows`
/// are by path and name.
fn groups(rows: &[VariableRow]) -> Vec<VariableGroup> {
    let mut found: BTreeMap<&[String], (&String, Vec<&VariableRow>)> = BTreeMap::new();
    for row in rows {
        if let Some(id) = &row.group {
            let (_, members) = found.entry(&row.files).or_insert_with(|| (id, Vec::new()));
            members.push(row);
        }
    }
    let mut groups: Vec<VariableGroup> = found
        .into_iter()
        .map(|(files, (id, members))| {
            let mut kinds: BTreeMap<VariableKind, u64> = BTreeMap::new();
            for row in &members {
                *kinds.entry(row.kind).or_default() += 1;
            }
            VariableGroup {
                id: id.clone(),
                files: files.to_vec(),
                variables: members.len() as u64,
                kinds: kinds
                    .into_iter()
                    .map(|(kind, variables)| VariableGroupKind { kind, variables })
                    .collect(),
                members: members
                    .into_iter()
                    .map(|row| VariableGroupMember {
                        path: row.path.clone(),
                        symbol: row.symbol.clone(),
                        kind: row.kind,
                    })
                    .collect(),
            }
        })
        .collect();
    groups.sort_by_key(|group| Reverse(group.variables));
    groups
}

/// The rows as JSON values, for CSV and HTML.
pub(crate) fn each_row<E>(
    variables: &Variables,
    mut visit: impl FnMut(&Value) -> Result<(), E>,
) -> Result<(), Stop<E>> {
    for row in &variables.rows {
        let row = serde_json::to_value(row).map_err(Stop::read)?;
        visit(&row).map_err(Stop::Visit)?;
    }
    Ok(())
}

/// The keys of a row in order.
pub(crate) fn columns() -> Vec<Column> {
    keys(&[
        &["base_kind"],
        &["declared_files"],
        &["entity_id"],
        &["files"],
        &["function_count"],
        &["group"],
        &["internal_linkage"],
        &["isr_shared"],
        &["kind"],
        &["line"],
        &["macro"],
        &["module"],
        &["path"],
        &["reasons"],
        &["status"],
        &["symbol"],
        &["uncompiled_files"],
        &["volatile"],
        &["writer_files"],
    ])
}

/// The `diagnostics` of the envelope.
pub(crate) fn diagnostics(variables: &Variables) -> Vec<Value> {
    crate::compare::version_warnings(&variables.incompatibilities)
        .into_iter()
        .map(|(code, message)| crate::compare::warning(code, &message))
        .collect()
}

/// The warnings of `--format csv`, on stderr.
pub(crate) fn stderr_warnings(variables: &Variables) -> Vec<String> {
    html_warnings(variables)
        .into_iter()
        .map(|(_, message)| message)
        .collect()
}

fn html_warnings(variables: &Variables) -> Vec<(String, String)> {
    let incompatibilities = &variables.incompatibilities;
    crate::compare::version_warnings(incompatibilities)
        .into_iter()
        .map(|(code, _)| (code.to_owned(), crate::compare::describe(incompatibilities)))
        .collect()
}

/// The name a value without fields has in JSON.
fn text(value: &impl Serialize) -> String {
    let value = serde_json::to_value(value).expect("a name serializes");
    value.as_str().unwrap_or_default().to_owned()
}

/// The document around the table of `--format html` (ADR-048): the counts and the
/// groups come before the variables (ADR-086).
pub(crate) fn html_document(variables: &Variables) -> crate::html::Document {
    let number = |value: Option<u64>| value.map(|value| value.to_string()).unwrap_or_default();
    let mut summary = vec![("Snapshot", variables.snapshot_id.to_string())];
    if let Some(base) = variables.base_snapshot_id {
        summary.push(("Base snapshot", base.to_string()));
    }
    summary.push(("Build profiles", variables.build_profile_ids.join(", ")));
    summary.push((
        "Names used without a definition",
        variables.external_names.to_string(),
    ));
    summary.push(("Tool version", env!("CARGO_PKG_VERSION").to_owned()));
    summary.push(("Note", NOTE.to_owned()));
    let counts = Section {
        id: "counts",
        title: "Counts",
        header: vec![
            "level",
            "module",
            "kind",
            "variables",
            "isr_shared",
            "base_variables",
            "base_isr_shared",
        ],
        rows: variables
            .counts
            .iter()
            .map(|one| {
                texts([
                    text(&one.level),
                    one.module.clone().unwrap_or_default(),
                    text(&one.kind),
                    one.variables.to_string(),
                    one.isr_shared.to_string(),
                    number(one.base_variables),
                    number(one.base_isr_shared),
                ])
            })
            .collect(),
    };
    let groups = Section {
        id: "groups",
        title: "Groups",
        header: vec!["id", "files", "variables", "kinds", "members"],
        rows: variables
            .groups
            .iter()
            .map(|group| {
                let kinds = group
                    .kinds
                    .iter()
                    .map(|one| format!("{}: {}", text(&one.kind), one.variables));
                let members = group
                    .members
                    .iter()
                    .map(|one| format!("{}: {} ({})", one.path, one.symbol, text(&one.kind)));
                vec![
                    Cell::Text(group.id.clone()),
                    Cell::Lines(group.files.clone()),
                    Cell::Text(group.variables.to_string()),
                    Cell::Lines(kinds.collect()),
                    Cell::Lines(members.collect()),
                ]
            })
            .collect(),
    };
    let removed = variables.removed.as_ref().map(|removed| Section {
        id: "removed",
        title: "Removed variables",
        header: vec!["path", "entity_id", "symbol", "module", "kind"],
        rows: removed
            .iter()
            .map(|one| {
                texts([
                    one.path.clone(),
                    one.entity_id.clone(),
                    one.symbol.clone(),
                    one.module.clone().unwrap_or_default(),
                    text(&one.kind),
                ])
            })
            .collect(),
    });
    let limits = Section {
        id: "isr_limits",
        title: "ISR limits",
        header: vec!["build_profile_id", "reason", "path", "entity_id", "symbol"],
        rows: variables
            .isr_limits
            .iter()
            .map(|one| {
                texts([
                    one.build_profile_id.clone(),
                    text(&one.reason),
                    one.path.clone().unwrap_or_default(),
                    one.entity_id.clone().unwrap_or_default(),
                    one.symbol.clone().unwrap_or_default(),
                ])
            })
            .collect(),
    };
    crate::html::Document {
        command: "lcm variables",
        rows_title: Some("Variables"),
        summary,
        warnings: html_warnings(variables),
        before: vec![counts, groups],
        sections: removed.into_iter().chain([limits]).collect(),
    }
}
