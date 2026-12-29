//! ADR-057: the dependency graph of the modules of each build profile, and
//! `CIRCULAR_DEPENDENCY_COUNT` from its strongly connected components.
//!
//! The graph is rebuilt from the stored files (the includes, the calls and the
//! `address`/`data` references), file by file, so the snapshot is never held. What is
//! kept is one small graph per profile: the module edges and the targets of the calls
//! that wait for the module of their function, which is known once every file has
//! been added.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use lcm_core::{
    Availability, CallTargetKind, DependencyKind, Evidence, FileSnapshot, Group, GroupLevel,
    IncludeTargetKind, ModuleEdge, ReportRow, Scope, SymbolTargetKind, UnavailableReason,
};
use serde_json::Number;

use super::{Acc, Entity, Error, Track};

pub(crate) const METRIC_ID: &str = "CIRCULAR_DEPENDENCY_COUNT";

/// The files of the modules in one profile and the edges between the modules.
struct ProfileGraph {
    /// A unit of the profile could not be analyzed at all (ADR-091): an edge
    /// may be missing.
    lost_unit: bool,
    /// The `FUNCTION_COUNT` values in E of the files of the modules: they decide
    /// whether the graph may lack an edge (ADR-057).
    files: Acc,
    /// The modules with a file in this profile, by number.
    modules: BTreeSet<usize>,
    edges: BTreeMap<(usize, usize), BTreeSet<DependencyKind>>,
    /// Calls by (module, called function), until the module of the function is known.
    calls: BTreeSet<(usize, String)>,
}

impl ProfileGraph {
    fn new() -> Self {
        Self {
            files: Acc::new(
                Entity::default(),
                Track {
                    values: false,
                    ratio: false,
                    as_stored: false,
                },
            ),
            modules: BTreeSet::new(),
            edges: BTreeMap::new(),
            calls: BTreeSet::new(),
            lost_unit: false,
        }
    }
}

/// The module graphs of every profile of a snapshot, filled by [`ModuleGraph::add_file`].
pub(crate) struct ModuleGraph {
    /// The module of each file by its path (ADR-040).
    modules: Arc<BTreeMap<String, String>>,
    /// The module ids in ascending order; a module's number is its place here.
    ids: Vec<String>,
    /// The module of the files of each function, by the function's ID.
    function_modules: HashMap<String, usize>,
    /// By profile number.
    profiles: Vec<ProfileGraph>,
}

impl ModuleGraph {
    pub(crate) fn new(modules: Option<Arc<BTreeMap<String, String>>>, profiles: usize) -> Self {
        let modules = modules.unwrap_or_default();
        let ids: BTreeSet<&String> = modules.values().collect();
        Self {
            ids: ids.into_iter().cloned().collect(),
            modules,
            function_modules: HashMap::new(),
            profiles: (0..profiles).map(|_| ProfileGraph::new()).collect(),
        }
    }

    /// Profile number `profile` has a unit that could not be analyzed at all.
    pub(crate) fn lost_unit(&mut self, profile: usize) {
        self.profiles[profile].lost_unit = true;
    }

    fn number(&self, path: &str) -> Option<usize> {
        let id = self.modules.get(path)?;
        Some(self.ids.binary_search(id).expect("a module id is listed"))
    }

    /// Adds one file: the module's edges it has in each profile. A file of no module
    /// has no edges and is no target of one (ADR-057).
    pub(crate) fn add_file(
        &mut self,
        file: &FileSnapshot,
        profile_ids: &[String],
    ) -> Result<(), Error> {
        let Some(from) = self.number(&file.path) else {
            return Ok(());
        };
        let profile = |id: &str| {
            profile_ids
                .iter()
                .position(|profile| profile == id)
                .ok_or_else(|| {
                    Error::Corrupt(format!("{} names the unknown profile {id}", file.path))
                })
        };
        for value in &file.values {
            if value.metric_id == "FUNCTION_COUNT" && value.scope == Scope::E {
                let id = value.build_profile_id.as_deref().ok_or_else(|| {
                    Error::Corrupt(format!("{}: FUNCTION_COUNT in E has no profile", file.path))
                })?;
                let graph = &mut self.profiles[profile(id)?];
                graph.files.add(value);
                graph.modules.insert(from);
            }
        }
        for function in &file.functions {
            self.function_modules.insert(function.id.clone(), from);
            for call in &function.calls {
                if let (CallTargetKind::Function, Some(target)) = (call.target_kind, &call.target) {
                    self.profiles[profile(&call.build_profile_id)?]
                        .calls
                        .insert((from, target.clone()));
                }
            }
        }
        for include in &file.includes {
            if include.target_kind == IncludeTargetKind::File {
                let graph = profile(&include.build_profile_id)?;
                self.edge(graph, from, &include.target, DependencyKind::Include);
            }
        }
        let functions = file.symbol_references.iter().map(|one| {
            let kind = DependencyKind::Address;
            (&one.build_profile_id, one.target_kind, &one.target, kind)
        });
        let variables = file.variable_references.iter().map(|one| {
            let kind = DependencyKind::Data;
            (&one.build_profile_id, one.target_kind, &one.target, kind)
        });
        for (id, target_kind, target, kind) in functions.chain(variables) {
            if let (SymbolTargetKind::File, Some(target)) = (target_kind, target) {
                let graph = profile(id)?;
                self.edge(graph, from, target, kind);
            }
        }
        Ok(())
    }

    /// The edge from module `from` to the module of the file `target`, if it has one
    /// and it is another module.
    fn edge(&mut self, profile: usize, from: usize, target: &str, kind: DependencyKind) {
        if let Some(to) = self.number(target).filter(|to| *to != from) {
            self.profiles[profile]
                .edges
                .entry((from, to))
                .or_default()
                .insert(kind);
        }
    }

    /// One row per (module, profile), in that order, once every file has been added.
    pub(crate) fn take_rows(&mut self, metric_id: &str, profile_ids: &[String]) -> Vec<ReportRow> {
        let function_modules = std::mem::take(&mut self.function_modules);
        let mut graphs = std::mem::take(&mut self.profiles);
        for graph in &mut graphs {
            for (from, function) in std::mem::take(&mut graph.calls) {
                if let Some(&to) = function_modules.get(&function).filter(|to| **to != from) {
                    graph
                        .edges
                        .entry((from, to))
                        .or_default()
                        .insert(DependencyKind::Call);
                }
            }
            let ends = graph.edges.keys().flat_map(|&(from, to)| [from, to]);
            let ends: Vec<usize> = ends.collect();
            graph.modules.extend(ends);
        }
        let solved: Vec<Option<Vec<usize>>> = graphs
            .iter()
            .map(|graph| {
                (!graph.lost_unit && graph.files.measured > 0 && graph.files.first_gap.is_none())
                    .then(|| components(self.ids.len(), &graph.edges))
            })
            .collect();
        let mut rows = Vec::new();
        for (module, id) in self.ids.iter().enumerate() {
            for (profile, graph) in graphs.iter().enumerate() {
                if !graph.modules.contains(&module) {
                    continue;
                }
                let group = Group {
                    entity: GroupLevel::Module,
                    path: None,
                    module: Some(id.clone()),
                    function: None,
                    macro_definition: None,
                    record: None,
                    variable: None,
                    scope: Scope::I,
                    build_profile_id: Some(profile_ids[profile].clone()),
                };
                let mut evidence = Evidence {
                    measured_count: graph.files.measured,
                    unknown_count: graph.files.unknown,
                    not_available_count: graph.files.not_available,
                    excluded_count: graph.files.excluded,
                    numerator_sum: None,
                    denominator_sum: None,
                    cycle_modules: None,
                    edges: None,
                };
                let mut stats: BTreeMap<String, Option<Number>> =
                    [("sum".to_owned(), None), ("entity_count".to_owned(), None)].into();
                let (availability, unavailable_reason) = match &solved[profile] {
                    Some(component) => {
                        let members: Vec<usize> = (0..self.ids.len())
                            .filter(|other| component[*other] == component[module])
                            .collect();
                        let others = members.len() as u64 - 1;
                        stats.insert("sum".to_owned(), Some(Number::from(others)));
                        stats.insert("entity_count".to_owned(), Some(Number::from(1)));
                        evidence.cycle_modules = Some(if others == 0 {
                            Vec::new()
                        } else {
                            members.iter().map(|m| self.ids[*m].clone()).collect()
                        });
                        evidence.edges = Some(
                            graph
                                .edges
                                .range((module, 0)..(module + 1, 0))
                                .map(|(&(_, to), kinds)| ModuleEdge {
                                    module: self.ids[to].clone(),
                                    kinds: kinds.iter().copied().collect(),
                                })
                                .collect(),
                        );
                        (Availability::Available, None)
                    }
                    // Nothing to build the graph from: null, never 0 (aggregation.md §4.2).
                    None if !graph.lost_unit && graph.files.set_is_empty() => (
                        Availability::NotApplicable,
                        Some(UnavailableReason::NotApplicable),
                    ),
                    // An edge may be missed, so a cycle may be too: no lower bound is given.
                    None => (
                        Availability::Unknown,
                        Some(UnavailableReason::IncompleteDependencyGraph),
                    ),
                };
                rows.push(ReportRow {
                    group,
                    metric_id: metric_id.to_owned(),
                    stats,
                    availability,
                    unavailable_reason,
                    evidence,
                    worst_profile: None,
                });
            }
        }
        rows
    }
}

/// The strongly connected component of each module (Tarjan's algorithm), as a
/// number; two modules are in one component exactly when their numbers are equal.
fn components(
    count: usize,
    edges: &BTreeMap<(usize, usize), BTreeSet<DependencyKind>>,
) -> Vec<usize> {
    let mut next: Vec<Vec<usize>> = vec![Vec::new(); count];
    for &(from, to) in edges.keys() {
        next[from].push(to);
    }
    const UNSEEN: usize = usize::MAX;
    let mut order = vec![UNSEEN; count];
    let mut low = vec![0; count];
    let mut on_stack = vec![false; count];
    let mut component = vec![UNSEEN; count];
    let mut stack = Vec::new();
    let mut seen = 0;
    let mut found = 0;
    for root in 0..count {
        if order[root] != UNSEEN {
            continue;
        }
        // The modules being visited, each with the next of its edges to follow.
        let mut work = vec![(root, 0)];
        order[root] = seen;
        low[root] = seen;
        seen += 1;
        stack.push(root);
        on_stack[root] = true;
        while let Some(frame) = work.last_mut() {
            let (module, follow) = *frame;
            if let Some(&to) = next[module].get(follow) {
                frame.1 += 1;
                if order[to] == UNSEEN {
                    order[to] = seen;
                    low[to] = seen;
                    seen += 1;
                    stack.push(to);
                    on_stack[to] = true;
                    work.push((to, 0));
                } else if on_stack[to] {
                    low[module] = low[module].min(order[to]);
                }
            } else {
                work.pop();
                if low[module] == order[module] {
                    while let Some(member) = stack.pop() {
                        on_stack[member] = false;
                        component[member] = found;
                        if member == module {
                            break;
                        }
                    }
                    found += 1;
                }
                if let Some(&(parent, _)) = work.last() {
                    low[parent] = low[parent].min(low[module]);
                }
            }
        }
    }
    component
}
