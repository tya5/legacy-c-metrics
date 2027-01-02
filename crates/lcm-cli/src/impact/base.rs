//! `lcm impact --base` (ADR-119): what changed between two snapshots, told by
//! the fingerprints, and the impact of each change, taken from both.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use lcm_core::{
    AnalysisStatus, FileSnapshot, FunctionSnapshot, Impact, ImpactChange, ImpactChanged,
    ImpactEntity, ImpactHow, ImpactLimit, ImpactLimitReason, ImpactRelation, ImpactRow, ImpactSide,
    ImpactUncompiled, ImpactUnfollowed, ImpactUnfollowedKind, Incompatibility, OutsideText,
    VariableSnapshot,
};
use lcm_storage::{ImpactFunction, StoredSnapshot};

use super::callers::Graph;
use super::{Found, functions_written, limit, tag_of, written};
use crate::completeness::incomplete_units;
use crate::failure::Failure;
use crate::html::{Cell, Document, Section};
use crate::report::Modules;

/// A result of `--base`, with what only its outputs need.
pub(crate) struct Based {
    pub(crate) impact: Impact,
    /// Of `--callers`: why a function may have more callers, for HTML.
    pub(crate) breaks: Vec<Vec<String>>,
    /// The version differences accepted by `--allow-incompatible`.
    pub(crate) incompatibilities: Vec<Incompatibility>,
}

/// A changed function or variable, as each side has it.
struct Change {
    out: ImpactChange,
    what: What,
}

enum What {
    Function {
        base: Option<ImpactFunction>,
        head: Option<ImpactFunction>,
    },
    Variable {
        name: String,
    },
}

/// What is read from the files of both snapshots.
#[derive(Default)]
struct Compared {
    changes: Vec<Change>,
    unfollowed: Vec<ImpactUnfollowed>,
    /// By the ID in the base: the same function in the head.
    head_of: HashMap<String, ImpactFunction>,
}

pub(crate) fn prepare_base(
    db: &Path,
    base: i64,
    snapshot: Option<i64>,
    config: Option<&Path>,
    callers: bool,
    allow_incompatible: bool,
) -> Result<Based, Failure> {
    let unreadable = |err| crate::report::unreadable(db, err);
    let modules = Modules::load(config)?;
    let head = StoredSnapshot::open(db, snapshot).map_err(unreadable)?;
    let base = StoredSnapshot::open(db, Some(base)).map_err(unreadable)?;
    let mut profiles = Vec::new();
    for stored in [&head, &base] {
        let of = stored.profiles().map_err(unreadable)?;
        if of.is_empty() {
            return Err(Failure::build_profile_required(
                stored.snapshot_id(),
                "variable uses and calls",
            ));
        }
        let ids: Vec<String> = of.into_iter().map(|one| one.build_profile_id).collect();
        profiles.push(ids);
    }
    let incompatibilities = lcm_diff::incompatibilities(
        (
            base.schema_version().map_err(unreadable)?,
            &base.formula_versions().map_err(unreadable)?,
        ),
        (
            head.schema_version().map_err(unreadable)?,
            &head.formula_versions().map_err(unreadable)?,
        ),
        &[],
    );
    if !incompatibilities.is_empty() && !allow_incompatible {
        return Err(Failure::base_mismatch(
            base.snapshot_id(),
            head.snapshot_id(),
            &incompatibilities,
        ));
    }
    let (head_profiles, base_profiles) = (&profiles[0], &profiles[1]);
    let common: BTreeSet<&str> = head_profiles
        .iter()
        .filter(|id| base_profiles.contains(id))
        .map(String::as_str)
        .collect();
    if common.is_empty() {
        return Err(Failure::no_common_profile(
            base.snapshot_id(),
            head.snapshot_id(),
        ));
    }

    let mut limits: BTreeSet<ImpactLimit> = BTreeSet::new();
    for (side, own, other) in [
        (ImpactSide::Base, base_profiles, head_profiles),
        (ImpactSide::Head, head_profiles, base_profiles),
    ] {
        for profile in own.iter().filter(|id| !other.contains(id)) {
            limits.insert(ImpactLimit {
                side: Some(side),
                ..limit(profile.clone(), ImpactLimitReason::ProfileInOneSnapshot)
            });
        }
    }
    for (side, stored) in [(ImpactSide::Base, &base), (ImpactSide::Head, &head)] {
        for (profile, path) in incomplete_units(stored).map_err(unreadable)? {
            if common.contains(profile.as_str()) {
                limits.insert(ImpactLimit {
                    path: Some(path),
                    side: Some(side),
                    ..limit(profile, ImpactLimitReason::IncompleteTranslationUnit)
                });
            }
        }
    }

    let mut compared = Compared::default();
    let files = crate::compare::pair_by_path(
        base.files_by_path().map_err(unreadable)?,
        head.files_by_path().map_err(unreadable)?,
    );
    for (base_file, head_file) in files {
        let base_file = base_file
            .map(|ordinal| base.read_file(ordinal))
            .transpose()
            .map_err(unreadable)?;
        let head_file = head_file
            .map(|ordinal| head.read_file(ordinal))
            .transpose()
            .map_err(unreadable)?;
        compared.file(base_file.as_ref(), head_file.as_ref(), &common);
    }
    compared
        .changes
        .sort_by(|a, b| order(&a.out).cmp(&order(&b.out)));
    compared
        .unfollowed
        .sort_by(|a, b| (&a.path, a.side, a.start_line).cmp(&(&b.path, b.side, b.start_line)));

    let graphs = (
        Graph::load(&base).map_err(unreadable)?,
        Graph::load(&head).map_err(unreadable)?,
    );
    let impact = Impacts {
        base: &base,
        head: &head,
        graphs: &graphs,
        head_of: &compared.head_of,
    };
    // By place and changed entity.
    let mut rows: BTreeMap<_, ImpactRow> = BTreeMap::new();
    let mut uncompiled: BTreeMap<_, ImpactUncompiled> = BTreeMap::new();
    let mut starts: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for change in &compared.changes {
        impact
            .of(change, &mut rows, &mut uncompiled, &mut limits, &mut starts)
            .map_err(unreadable)?;
    }

    let mut followed = Vec::new();
    if callers {
        let mut found = Found::default();
        followed = graphs
            .1
            .follow(&head, starts, &mut found)
            .map_err(unreadable)?;
        limits.extend(on(ImpactSide::Head, found.limits));
    }

    let mut rows: Vec<ImpactRow> = rows.into_values().collect();
    let modules_of_head = modules.of(&head, db)?;
    let modules_of_base = modules.of(&base, db)?;
    let module = |path: &str| {
        modules_of_head
            .get(path)
            .or_else(|| modules_of_base.get(path))
            .cloned()
    };
    for row in &mut rows {
        row.module = module(&row.path);
    }
    let mut uncompiled: Vec<ImpactUncompiled> = uncompiled.into_values().collect();
    for one in &mut uncompiled {
        one.module = module(&one.path);
    }
    for (one, _) in &mut followed {
        one.module = module(&one.path);
    }
    let changes: Vec<ImpactChange> = compared
        .changes
        .into_iter()
        .map(|change| ImpactChange {
            module: module(&change.out.path),
            ..change.out
        })
        .collect();
    // A profile only one snapshot has is not compared: `limits` tells it.
    let compared_profiles: Vec<String> = head_profiles
        .iter()
        .filter(|id| common.contains(id.as_str()))
        .cloned()
        .collect();
    let counts = super::counts(compared_profiles, &rows, &limits);
    let breaks = followed.iter().map(|(_, why)| why.clone()).collect();
    let impact = Impact {
        snapshot_id: head.snapshot_id(),
        base_snapshot_id: Some(base.snapshot_id()),
        changes: Some(changes),
        unfollowed: Some(compared.unfollowed),
        rows,
        callers: callers.then(|| followed.into_iter().map(|(one, _)| one).collect()),
        uncompiled,
        counts,
        limits: limits.into_iter().collect(),
    };
    Ok(Based {
        impact,
        breaks,
        incompatibilities,
    })
}

fn order(change: &ImpactChange) -> (&str, u32, ImpactEntity, &Option<String>) {
    (
        &change.path,
        change.line,
        change.entity,
        // The ID it is shown by: the head's, or of a removed one the base's.
        change
            .entity_id
            .as_ref()
            .map_or(&change.base_entity_id, |_| &change.entity_id),
    )
}

fn on(side: ImpactSide, limits: BTreeSet<ImpactLimit>) -> impl Iterator<Item = ImpactLimit> {
    limits.into_iter().map(move |limit| ImpactLimit {
        side: Some(side),
        ..limit
    })
}

/// The function as the impact rules take it.
fn function(path: &str, one: &FunctionSnapshot) -> ImpactFunction {
    ImpactFunction {
        path: path.to_owned(),
        id: one.id.clone(),
        name: one.name.clone(),
        effective_name: one.effective_name.clone(),
    }
}

/// Whether a unit of the file in `profile` could not give what E reads, so a
/// record that is not there may only be unknown.
fn partial(file: Option<&FileSnapshot>, profile: &str) -> bool {
    file.is_some_and(|file| {
        file.profiles.iter().any(|one| {
            one.build_profile_id == profile && one.analysis_status == AnalysisStatus::Partial
        })
    })
}

/// The profiles of an entity only one side has: those it is compiled in, without
/// those where the other side cannot tell. `None`: no profile can tell.
fn only_in<'a>(
    compiled: impl Iterator<Item = &'a str>,
    other: Option<&FileSnapshot>,
    unrecorded_when_partial: bool,
    common: &BTreeSet<&str>,
) -> Option<Vec<String>> {
    let compiled: Vec<&str> = compiled.filter(|id| common.contains(id)).collect();
    let told: Vec<String> = compiled
        .iter()
        .filter(|id| !(unrecorded_when_partial && partial(other, id)))
        .map(|id| (*id).to_owned())
        .collect();
    (compiled.is_empty() || !told.is_empty()).then_some(told)
}

impl Compared {
    /// The file of one path, as each snapshot has it.
    fn file(
        &mut self,
        base: Option<&FileSnapshot>,
        head: Option<&FileSnapshot>,
        common: &BTreeSet<&str>,
    ) {
        let Some(path) = head.or(base).map(|file| file.path.clone()) else {
            return;
        };
        let first = self.changes.len();
        for (before, after) in lcm_diff::function_pairs(base, head) {
            if let (Some(before), Some(after)) = (before, after) {
                self.head_of
                    .insert(before.id.clone(), function(&path, after));
            }
            let found = match (before, after) {
                (Some(before), Some(after)) => changed_function(before, after, common),
                (Some(one), None) | (None, Some(one)) => {
                    let (how, other) = if after.is_some() {
                        (ImpactHow::Added, base)
                    } else {
                        (ImpactHow::Removed, head)
                    };
                    let compiled = one.compiled.iter().map(|c| c.build_profile_id.as_str());
                    // Only an `effective_only` function has no record without E.
                    let unrecorded = one.written_sha256.is_none();
                    only_in(compiled, other, unrecorded, common)
                        .map(|profiles| (vec![how], profiles))
                }
                (None, None) => None,
            };
            let Some((how, build_profile_ids)) = found else {
                continue;
            };
            let shown = after.or(before).expect("one side at least");
            self.changes.push(Change {
                out: ImpactChange {
                    entity: ImpactEntity::Function,
                    path: path.clone(),
                    line: shown.source_range.start[0],
                    entity_id: after.map(|one| one.id.clone()),
                    base_entity_id: before.map(|one| one.id.clone()),
                    symbol: shown.name.clone(),
                    module: None,
                    how,
                    build_profile_ids,
                },
                what: What::Function {
                    base: before.map(|one| function(&path, one)),
                    head: after.map(|one| function(&path, one)),
                },
            });
        }
        self.variables(&path, base, head, common);
        self.outside(&path, base, head, first);
    }

    fn variables(
        &mut self,
        path: &str,
        base: Option<&FileSnapshot>,
        head: Option<&FileSnapshot>,
        common: &BTreeSet<&str>,
    ) {
        let named = |file: Option<&'_ FileSnapshot>| -> BTreeMap<String, VariableSnapshot> {
            file.map(|file| &file.variables[..])
                .unwrap_or_default()
                .iter()
                .map(|one| (one.name.clone(), one.clone()))
                .collect()
        };
        let (before, after) = (named(base), named(head));
        let names: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
        for name in names {
            let (before, after) = (before.get(name), after.get(name));
            let found = match (before, after) {
                (Some(before), Some(after)) => {
                    let of = |one: &VariableSnapshot, id: &str| {
                        one.profiles
                            .iter()
                            .find(|p| p.build_profile_id == id)
                            .map(|p| p.compiled_sha256.clone())
                    };
                    let differs: Vec<String> = common
                        .iter()
                        .filter(|id| match (of(before, id), of(after, id)) {
                            (Some(b), Some(h)) => b.is_some() && h.is_some() && b != h,
                            (Some(_), None) => !partial(head, id),
                            (None, Some(_)) => !partial(base, id),
                            (None, None) => false,
                        })
                        .map(|id| (*id).to_owned())
                        .collect();
                    (!differs.is_empty()).then(|| (vec![ImpactHow::Compiled], differs))
                }
                (Some(one), None) | (None, Some(one)) => {
                    let (how, other) = if after.is_some() {
                        (ImpactHow::Added, base)
                    } else {
                        (ImpactHow::Removed, head)
                    };
                    let compiled = one.profiles.iter().map(|p| p.build_profile_id.as_str());
                    only_in(compiled, other, true, common).map(|profiles| (vec![how], profiles))
                }
                (None, None) => None,
            };
            let Some((how, build_profile_ids)) = found else {
                continue;
            };
            let shown = after.or(before).expect("one side at least");
            self.changes.push(Change {
                out: ImpactChange {
                    entity: ImpactEntity::Variable,
                    path: path.to_owned(),
                    line: shown.position[0],
                    entity_id: after.map(|one| one.id.clone()),
                    base_entity_id: before.map(|one| one.id.clone()),
                    symbol: Some(name.clone()),
                    module: None,
                    how,
                    build_profile_ids,
                },
                what: What::Variable { name: name.clone() },
            });
        }
    }

    /// The text outside the functions that one side has more of. `first`: where
    /// the changes of this file start.
    fn outside(
        &mut self,
        path: &str,
        base: Option<&FileSnapshot>,
        head: Option<&FileSnapshot>,
        first: usize,
    ) {
        for (side, file, other) in [
            (ImpactSide::Base, base, head),
            (ImpactSide::Head, head, base),
        ] {
            let Some(file) = file else { continue };
            let mut others: HashMap<&str, usize> = HashMap::new();
            for one in other.map(|file| &file.outside[..]).unwrap_or_default() {
                *others.entry(&one.sha256).or_default() += 1;
            }
            let more: Vec<&OutsideText> = file
                .outside
                .iter()
                .filter(|one| match others.get_mut(one.sha256.as_str()) {
                    Some(left) if *left > 0 => {
                        *left -= 1;
                        false
                    }
                    _ => true,
                })
                .collect();
            // The definitions that `changes` already tells.
            let told: Vec<u32> = self.changes[first..]
                .iter()
                .filter_map(|change| match &change.what {
                    What::Variable { name } => file
                        .variables
                        .iter()
                        .find(|one| &one.name == name)
                        .map(|one| one.position[0]),
                    What::Function { base, head } => {
                        let one = match side {
                            ImpactSide::Base => base,
                            ImpactSide::Head => head,
                        };
                        let id = &one.as_ref()?.id;
                        file.functions
                            .iter()
                            .find(|f| &f.id == id && f.written_sha256.is_none())
                            .map(|f| f.source_range.start[0])
                    }
                })
                .collect();
            for one in more {
                let within = |line: u32| (one.start_line..=one.end_line).contains(&line);
                if told.iter().any(|&line| within(line)) {
                    continue;
                }
                let (kind, symbol) = defined_in(file, one);
                self.unfollowed.push(ImpactUnfollowed {
                    side,
                    path: path.to_owned(),
                    start_line: one.start_line,
                    end_line: one.end_line,
                    kind,
                    symbol,
                });
            }
        }
    }
}

/// What the element is the definition of: the macro on its first line (a
/// `#define` inside a struct is an element of its own), else the record or enum
/// written first in it.
fn defined_in(
    file: &FileSnapshot,
    element: &OutsideText,
) -> (ImpactUnfollowedKind, Option<String>) {
    let within = |line: u32| (element.start_line..=element.end_line).contains(&line);
    if let Some(one) = file
        .macros
        .iter()
        .find(|m| m.source_range.start[0] == element.start_line)
    {
        return (ImpactUnfollowedKind::Macro, Some(one.name.clone()));
    }
    let position = |id: &str| -> Option<[u32; 2]> {
        let parts: Vec<serde_json::Value> = serde_json::from_str(id).ok()?;
        serde_json::from_value(parts.get(1)?.clone()).ok()
    };
    let records = file.records.iter().map(|one| {
        let name = one.known_as().map(str::to_owned);
        (one.source_range.start, ImpactUnfollowedKind::Record, name)
    });
    let enums = file.enums.iter().filter_map(|one| {
        Some((
            position(&one.id)?,
            ImpactUnfollowedKind::Enum,
            one.name.clone(),
        ))
    });
    records
        .chain(enums)
        .filter(|(start, ..)| within(start[0]))
        .min_by_key(|(start, ..)| *start)
        .map_or((ImpactUnfollowedKind::Other, None), |(_, kind, name)| {
            (kind, name)
        })
}

/// How a function that both sides have changed, and in which profiles.
fn changed_function(
    before: &FunctionSnapshot,
    after: &FunctionSnapshot,
    common: &BTreeSet<&str>,
) -> Option<(Vec<ImpactHow>, Vec<String>)> {
    let written = matches!(
        (&before.written_sha256, &after.written_sha256),
        (Some(b), Some(h)) if b != h
    );
    let of = |one: &FunctionSnapshot, id: &str| {
        one.compiled
            .iter()
            .find(|c| c.build_profile_id == id)
            .map(|c| c.compiled_sha256.clone())
    };
    let mut compiled = false;
    let mut profiles = Vec::new();
    for id in common {
        match (of(before, id), of(after, id)) {
            (Some(Some(b)), Some(Some(h))) if b == h => {}
            (Some(Some(_)), Some(Some(_))) | (Some(Some(_)), None) | (None, Some(Some(_))) => {
                compiled = true;
                profiles.push((*id).to_owned());
            }
            (None, None) => {}
            // A side is not available, which does not say it is compiled there:
            // a written change cannot be told apart from a compiled one.
            _ if written => profiles.push((*id).to_owned()),
            _ => {}
        }
    }
    let how: Vec<ImpactHow> = [
        written.then_some(ImpactHow::Written),
        compiled.then_some(ImpactHow::Compiled),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!how.is_empty()).then_some((how, profiles))
}

/// The two snapshots the impact of a change is taken from.
struct Impacts<'a> {
    base: &'a StoredSnapshot,
    head: &'a StoredSnapshot,
    graphs: &'a (Graph, Graph),
    head_of: &'a HashMap<String, ImpactFunction>,
}

type Place = (
    String,
    ImpactRelation,
    Option<String>,
    String,
    Option<String>,
    ImpactChanged,
);
type Written = (String, u32, Option<String>, Option<String>);

fn place(row: &ImpactRow) -> Place {
    (
        row.build_profile_id.clone(),
        row.relation,
        row.variable.clone(),
        row.path.clone(),
        row.entity_id.clone(),
        row.changed.clone().expect("a row of a change"),
    )
}

impl Impacts<'_> {
    /// The rows, places and limits of one change.
    fn of(
        &self,
        change: &Change,
        rows: &mut BTreeMap<Place, ImpactRow>,
        uncompiled: &mut BTreeMap<Written, ImpactUncompiled>,
        limits: &mut BTreeSet<ImpactLimit>,
        starts: &mut BTreeMap<String, BTreeSet<String>>,
    ) -> Result<(), lcm_storage::Error> {
        let one = &change.out;
        let changed = ImpactChanged {
            entity: one.entity,
            path: one.path.clone(),
            entity_id: one
                .entity_id
                .clone()
                .or_else(|| one.base_entity_id.clone())
                .expect("one side at least"),
            symbol: one.symbol.clone(),
        };
        // The names written where no build compiles them: those of the head,
        // of a removed one those of the base.
        let removed = one.entity_id.is_none();
        let (side, stored, graph) = if removed {
            (ImpactSide::Base, self.base, &self.graphs.0)
        } else {
            (ImpactSide::Head, self.head, &self.graphs.1)
        };
        let found = match &change.what {
            What::Function { base, head } => {
                let shown = head.as_ref().or(base.as_ref()).expect("one side at least");
                functions_written(stored, graph, std::slice::from_ref(shown), None)?
            }
            What::Variable { name } => {
                written(stored, name, Some(&one.path), &stored.files_defining(name)?)?
            }
        };
        for place in found {
            let key = (
                place.path.clone(),
                place.line,
                place.entity_id.clone(),
                place.macro_name.clone(),
            );
            uncompiled.entry(key).or_insert(ImpactUncompiled {
                side: Some(side),
                ..place
            });
        }
        if let What::Function {
            head: Some(head), ..
        } = &change.what
        {
            for profile in &one.build_profile_ids {
                starts
                    .entry(profile.clone())
                    .or_default()
                    .insert(head.id.clone());
            }
        }
        if one.build_profile_ids.is_empty() {
            return Ok(());
        }
        // The head first: its facts are the row's where both sides have it.
        for (side, stored, graph) in [
            (ImpactSide::Head, self.head, &self.graphs.1),
            (ImpactSide::Base, self.base, &self.graphs.0),
        ] {
            let mut found = Found::default();
            match &change.what {
                What::Function { base, head } => {
                    let own = match side {
                        ImpactSide::Base => base,
                        ImpactSide::Head => head,
                    };
                    let Some(own) = own else { continue };
                    found.function(stored, graph, std::slice::from_ref(own))?;
                }
                What::Variable { name } => {
                    let files = stored.files_defining(name)?;
                    if !files.contains(&one.path) {
                        continue;
                    }
                    let uses = stored.uses_named(name)?;
                    found.variable(stored, Some(one.path.clone()), name, uses, &files)?;
                }
            }
            let profile_of = |id: &String| one.build_profile_ids.contains(id);
            limits.extend(on(side, found.limits).filter(|l| profile_of(&l.build_profile_id)));
            for row in found.rows.into_values() {
                if !profile_of(&row.build_profile_id) {
                    continue;
                }
                let Some(mut row) = self.in_head(side, row)? else {
                    continue;
                };
                row.changed = Some(changed.clone());
                row.sides = Some(Vec::new());
                let sides = rows
                    .entry(place(&row))
                    .or_insert(row)
                    .sides
                    .as_mut()
                    .expect("a row of a change");
                if let Err(at) = sides.binary_search(&side) {
                    sides.insert(at, side);
                }
            }
        }
        Ok(())
    }

    /// `row` with the function or initializer as the head has it; `None` where
    /// the head does not have it.
    fn in_head(
        &self,
        side: ImpactSide,
        mut row: ImpactRow,
    ) -> Result<Option<ImpactRow>, lcm_storage::Error> {
        if side == ImpactSide::Head {
            return Ok(Some(row));
        }
        match &row.entity_id {
            Some(id) => {
                let Some(head) = self.head_of.get(id) else {
                    return Ok(None);
                };
                row.path = head.path.clone();
                row.entity_id = Some(head.id.clone());
                row.symbol = head.name.clone();
                Ok(Some(row))
            }
            // An initializer has no ID: the head has one that uses a variable
            // of this name in the same file.
            None => {
                let name = row.variable.as_deref().unwrap_or_default();
                let found = self.head.uses_named(name)?.into_iter().any(|one| {
                    one.function.is_none()
                        && one.path == row.path
                        && one.build_profile_id == row.build_profile_id
                });
                Ok(found.then_some(row))
            }
        }
    }
}

/// What `--base` adds to the document of `--format html`: the changes before the
/// rows, the changes nothing is told for after them, and the side of a limit.
pub(super) fn sections(
    document: &mut Document,
    impact: &Impact,
    changes: &[ImpactChange],
    unfollowed: &[ImpactUnfollowed],
) {
    let base = impact.base_snapshot_id.unwrap_or_default();
    document
        .summary
        .insert(0, ("Base snapshot", base.to_string()));
    document.rows_title = Some("Impact");
    let cell = |value: &Option<String>| Cell::Text(value.clone().unwrap_or_default());
    let text = |value: String| Cell::Text(value);
    document.before.push(Section {
        id: "changes",
        title: "Changes",
        header: vec![
            "entity",
            "path",
            "line",
            "symbol",
            "module",
            "how",
            "build_profile_ids",
            "entity_id",
            "base_entity_id",
        ],
        rows: changes
            .iter()
            .map(|one| {
                vec![
                    text(tag_of(one.entity)),
                    text(one.path.clone()),
                    text(one.line.to_string()),
                    cell(&one.symbol),
                    cell(&one.module),
                    Cell::Lines(one.how.iter().map(tag_of).collect()),
                    Cell::Lines(one.build_profile_ids.clone()),
                    cell(&one.entity_id),
                    cell(&one.base_entity_id),
                ]
            })
            .collect(),
    });
    document.sections.insert(
        0,
        Section {
            id: "unfollowed",
            title: "Changes with no impact told",
            header: vec!["side", "path", "start_line", "end_line", "kind", "symbol"],
            rows: unfollowed
                .iter()
                .map(|one| {
                    vec![
                        text(tag_of(one.side)),
                        text(one.path.clone()),
                        text(one.start_line.to_string()),
                        text(one.end_line.to_string()),
                        text(tag_of(one.kind)),
                        cell(&one.symbol),
                    ]
                })
                .collect(),
        },
    );
    for section in &mut document.sections {
        let sides: Vec<Option<ImpactSide>> = match section.id {
            "limits" => impact.limits.iter().map(|one| one.side).collect(),
            "uncompiled" => impact.uncompiled.iter().map(|one| one.side).collect(),
            _ => continue,
        };
        section.header.push("side");
        for (row, side) in section.rows.iter_mut().zip(sides) {
            row.push(Cell::Text(side.map(tag_of).unwrap_or_default()));
        }
    }
}
