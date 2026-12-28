//! ADR-046: one profile's function call graph, from the calls every unit of
//! the profile observed in the analyzed functions, and the values of a
//! function computed from it. A function's `FAN_IN` comes from every unit that
//! can call it, also units analyzed after its file was stored, so the edges and
//! `FAN_OUT`/`FAN_IN` are written once every unit has been analyzed. ADR-066:
//! `RECURSIVE_CALL_COUNT` is read from the same graph's strongly connected
//! components.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use lcm_core::{
    Availability, CallRecord, CallTargetKind, EntityKind, FunctionSnapshot, MetricValue, Scope,
    UnavailableReason,
};
use lcm_cpp_bridge::{
    CalleeRecord, FunctionCalls, ProfileResult, ProfileStatus, SourceEffect, WrittenBraces,
};

use crate::analyze::{AnalyzeError, build_metric};
use crate::config::Embedded;
use crate::findings::library_name;
use crate::scc;
use crate::source_metrics::Reading;

/// How a function record is identified within its file, the same when a unit
/// reports it and when the file is stored (ADR-022, ADR-024).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum FunctionKey {
    /// The file's source function by position.
    Source(u32),
    /// An `effective_only` definition by its written braces.
    Written(WrittenBraces),
    /// An `effective_only` definition with braces from a macro expansion, of
    /// a unit's own file: by its position in the unit's result (one profile).
    Unit(u32),
    /// The same in a header: by where its expansion starts and its name (one
    /// profile).
    Generated { start: [u32; 2], name: String },
}

/// A function record: its file's ledger number and its key.
type Record = (u32, FunctionKey);

/// Whom one call names, as a unit reports it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Callee {
    /// A function defined in an analyzed file of the caller's unit: the call
    /// binds to that definition (ADR-046 supplement from the E26 question).
    Record(Record),
    /// Any other callee: its name and whether it has external linkage.
    Name(String, bool),
}

/// What the units observed of one function in one profile.
#[derive(Default)]
struct Observed {
    /// The function's Clang name.
    name: String,
    external_linkage: bool,
    /// The calls by callee, in the order of the callees (a list: a map of
    /// each of a hundred thousand functions costs a node of its own).
    direct: Vec<(Callee, i64)>,
    indirect: i64,
    /// ADR-069 supplement: how often each library name is called, Clang's
    /// `__builtin_` functions included (ADR-067's counts read it).
    named: BTreeMap<String, i64>,
}

/// Count `count` calls to `to` in `calls`, kept in the order of the callees.
fn add_calls<T: Ord>(calls: &mut Vec<(T, i64)>, to: T, count: i64) {
    match calls.binary_search_by(|(callee, _)| callee.cmp(&to)) {
        Ok(at) => calls[at].1 += count,
        Err(at) => calls.insert(at, (to, count)),
    }
}

/// The functions of one file in one profile, as the units observed them.
#[derive(Default)]
struct Bucket {
    functions: HashMap<FunctionKey, Observed>,
    /// A unit that observed the file is `partial`.
    partial: bool,
}

/// One file in one profile: as its own unit observed it, and as the units
/// that read it as a header did. A file that is a unit of the profile takes
/// its record from that unit only (ADR-024), so its calls do too.
#[derive(Default)]
struct FileCalls {
    own: Option<Bucket>,
    read: Bucket,
}

impl FileCalls {
    fn decided(&self) -> &Bucket {
        self.own.as_ref().unwrap_or(&self.read)
    }

    fn decided_mut(&mut self) -> &mut Bucket {
        self.own.as_mut().unwrap_or(&mut self.read)
    }
}

/// A stored function record.
struct Stored {
    ordinal: usize,
    path: String,
    /// Its position in its file.
    function: usize,
    id: String,
    file: u32,
    key: FunctionKey,
    /// Its `E_COMPLEXITY` availability by profile number; a profile it has no
    /// value in has no record of it.
    effective: Vec<Option<(Availability, Option<UnavailableReason>)>>,
}

/// The calls the units of each profile observed in the analyzed files.
pub(crate) struct CallLedger {
    profiles: Vec<String>,
    /// By profile, then by file ledger number.
    files: Vec<HashMap<u32, FileCalls>>,
    /// By profile: a unit of the profile is `partial`.
    partial: Vec<bool>,
    stored: Vec<Stored>,
    /// ADR-067: the names `HEAP_API_COUNT` counts calls to.
    heap_apis: BTreeSet<String>,
    /// ADR-067: the names `BLOCKING_CALL_COUNT` counts calls to; `None`
    /// without `blocking_apis` in the configuration.
    blocking_apis: Option<BTreeSet<String>>,
}

/// ADR-067: the standard heap functions, before the configuration's `heap_apis`.
const STANDARD_HEAP_APIS: [&str; 5] = ["malloc", "calloc", "realloc", "free", "aligned_alloc"];

/// The edges and `FAN_OUT`/`FAN_IN` of one stored function.
pub(crate) struct FunctionCallValues {
    pub(crate) ordinal: usize,
    pub(crate) path: String,
    /// Its position in its file.
    pub(crate) function: usize,
    pub(crate) values: Vec<MetricValue>,
    pub(crate) calls: Vec<CallRecord>,
}

/// One function of a unit's result: its key, its Clang name and its calls.
pub(crate) type UnitFunction<'a> = (FunctionKey, &'a str, &'a FunctionCalls);

/// The functions of a unit's result that an E function corresponds to.
pub(crate) fn unit_functions<'a>(
    functions: &'a [SourceEffect],
    effective_only: &'a [lcm_cpp_bridge::EffectiveOnlyFunction],
    main: bool,
) -> impl Iterator<Item = UnitFunction<'a>> {
    let source = functions
        .iter()
        .enumerate()
        .filter_map(|(index, function)| {
            Some((
                FunctionKey::Source(number(index)),
                function.name.as_deref()?,
                function.calls.as_ref()?,
            ))
        });
    let only = effective_only
        .iter()
        .enumerate()
        .map(move |(index, function)| {
            (
                only_key(function, index, main),
                function.name.as_str(),
                &function.calls,
            )
        });
    source.chain(only)
}

pub(crate) fn only_key(
    function: &lcm_cpp_bridge::EffectiveOnlyFunction,
    index: usize,
    main: bool,
) -> FunctionKey {
    match function.braces {
        Some(braces) => FunctionKey::Written(braces),
        None if main => FunctionKey::Unit(number(index)),
        None => FunctionKey::Generated {
            start: function.source_range.start,
            name: function.name.clone(),
        },
    }
}

fn number(index: usize) -> u32 {
    u32::try_from(index).expect("fewer than 2^32 functions")
}

impl CallLedger {
    pub(crate) fn new(profiles: Vec<String>, embedded: &Embedded) -> Self {
        let count = profiles.len();
        Self {
            profiles,
            files: (0..count).map(|_| HashMap::new()).collect(),
            partial: vec![false; count],
            stored: Vec::new(),
            heap_apis: STANDARD_HEAP_APIS
                .iter()
                .map(|name| (*name).to_owned())
                .chain(embedded.heap_apis.iter().cloned())
                .collect(),
            blocking_apis: embedded.blocking_apis.clone(),
        }
    }

    /// The calls one unit of profile number `profile` observed. `files` are
    /// its analyzed files as ledger numbers (its own file, then its headers;
    /// `None`: excluded, ADR-023). An error that withheld the unit's E leaves
    /// no calls.
    pub(crate) fn observe_unit(
        &mut self,
        profile: usize,
        files: &[Option<u32>],
        result: &ProfileResult,
    ) -> Result<(), AnalyzeError> {
        let partial = result.status == ProfileStatus::Partial;
        self.partial[profile] |= partial;
        let unit_files: Vec<(Vec<FunctionKey>, Vec<UnitFunction>)> =
            std::iter::once((&result.functions, &result.effective_only, true))
                .chain(
                    result
                        .headers
                        .iter()
                        .map(|header| (&header.functions, &header.effective_only, false)),
                )
                .map(|(functions, effective_only, main)| {
                    let only_keys = effective_only
                        .iter()
                        .enumerate()
                        .map(|(index, function)| only_key(function, index, main))
                        .collect();
                    (
                        only_keys,
                        unit_functions(functions, effective_only, main).collect(),
                    )
                })
                .collect();
        if unit_files.len() != files.len() {
            return Err(AnalyzeError::Analysis(
                "the unit's files and its results differ in number".into(),
            ));
        }
        let callee = |record: &CalleeRecord, name: &str, external: bool| {
            let file = *files
                .get(record.file as usize)
                .ok_or_else(|| AnalyzeError::Analysis("a call names no analyzed file".into()))?;
            // A function of an excluded file is not an analyzed function.
            let Some(file) = file else {
                return Ok(Callee::Name(name.to_owned(), external));
            };
            let key = if record.effective_only {
                unit_files[record.file as usize]
                    .0
                    .get(record.index as usize)
                    .cloned()
                    .ok_or_else(|| {
                        AnalyzeError::Analysis("a call names no effective_only function".into())
                    })?
            } else {
                FunctionKey::Source(record.index)
            };
            Ok::<_, AnalyzeError>(Callee::Record((file, key)))
        };
        for (at, (file, (_, functions))) in files.iter().zip(&unit_files).enumerate() {
            // The calls of an excluded file's functions are not recorded.
            let Some(file) = *file else { continue };
            let entry = self.files[profile].entry(file).or_default();
            let bucket = if at == 0 {
                entry.own.get_or_insert_with(Bucket::default)
            } else {
                &mut entry.read
            };
            bucket.partial |= partial;
            for (key, name, calls) in functions {
                let mut direct = Vec::with_capacity(calls.direct.len());
                for call in &calls.direct {
                    let to = match &call.record {
                        Some(record) => callee(record, &call.name, call.external_linkage)?,
                        None => Callee::Name(call.name.clone(), call.external_linkage),
                    };
                    direct.push((to, call.count));
                }
                let observed = bucket
                    .functions
                    .entry(key.clone())
                    .or_insert_with(|| Observed {
                        name: (*name).to_owned(),
                        external_linkage: calls.external_linkage,
                        ..Observed::default()
                    });
                // ADR-046: a header function's edges are summed across units.
                for (to, count) in direct {
                    add_calls(&mut observed.direct, to, count);
                }
                observed.indirect += calls.indirect;
                for site in &calls.sites {
                    *observed
                        .named
                        .entry(library_name(&site.name).to_owned())
                        .or_default() += 1;
                }
            }
        }
        Ok(())
    }

    /// The file numbered `file` is stored as the `ordinal`th with `functions`,
    /// whose keys are `keys`.
    pub(crate) fn stored(
        &mut self,
        ordinal: usize,
        file: u32,
        path: &str,
        functions: &[FunctionSnapshot],
        keys: Vec<FunctionKey>,
    ) {
        if self.profiles.is_empty() {
            return;
        }
        for (index, (function, key)) in functions.iter().zip(keys).enumerate() {
            let effective = self
                .profiles
                .iter()
                .map(|profile| {
                    function
                        .values
                        .iter()
                        .find(|value| {
                            value.metric_id == "E_COMPLEXITY"
                                && value.build_profile_id.as_deref() == Some(profile)
                        })
                        .map(|value| (value.availability, value.unavailable_reason))
                })
                .collect();
            self.stored.push(Stored {
                ordinal,
                path: path.to_owned(),
                function: index,
                id: function.id.clone(),
                file,
                key,
                effective,
            });
        }
    }

    /// Hand the edges and values of every stored function to `emit`, function
    /// by function, each as it is built (the values of all the functions are
    /// never held at once). `emit` gives `false` to stop; this gives whether
    /// every function was handed over.
    pub(crate) fn into_values(
        mut self,
        emit: &mut dyn FnMut(FunctionCallValues) -> bool,
    ) -> Result<bool, AnalyzeError> {
        let graphs: Vec<Graph> = (0..self.profiles.len())
            .map(|profile| Graph::new(&mut self, profile))
            .collect();
        let recursion: Vec<Recursion> = graphs
            .iter()
            .map(|graph| (graph.recursive_calls(false), graph.recursive_calls(true)))
            .collect();
        for stored in &self.stored {
            let mut values = Vec::new();
            let mut calls = Vec::new();
            for ((profile, graph), recursion) in self.profiles.iter().zip(&graphs).zip(&recursion) {
                let number = graph.profile;
                let Some(effective) = stored.effective[number] else {
                    continue;
                };
                let record = (stored.file, stored.key.clone());
                let observed = self.files[number]
                    .get(&stored.file)
                    .and_then(|file| file.decided().functions.get(&stored.key));
                let edges = graph.edges.get(&record);
                let fan_out = match effective {
                    (Availability::Available, _) => {
                        let edges = edges.ok_or_else(|| no_calls(&stored.id))?;
                        Reading::available(
                            (edges
                                .iter()
                                .filter(|(target, _)| *target != Target::Indirect)
                                .count() as i64)
                                .into(),
                        )
                    }
                    (availability, reason) => Reading::unavailable(
                        availability,
                        reason.expect("an unavailable value has a reason"),
                    ),
                };
                let fan_in = self.fan_in(graph, stored, effective, observed)?;
                let recursive = self.recursive_call_count(
                    recursion,
                    stored,
                    effective,
                    number,
                    edges.is_some(),
                )?;
                let heap = api_calls(effective, observed, Some(&self.heap_apis))?;
                let blocking = api_calls(effective, observed, self.blocking_apis.as_ref())?;
                for (metric, reading) in [
                    ("FAN_OUT", fan_out),
                    ("FAN_IN", fan_in),
                    ("RECURSIVE_CALL_COUNT", recursive),
                    ("HEAP_API_COUNT", heap),
                    ("BLOCKING_CALL_COUNT", blocking),
                ] {
                    values.push(build_metric(
                        metric,
                        Scope::I,
                        EntityKind::Function,
                        &stored.id,
                        Some(profile),
                        reading,
                    )?);
                }
                for (target, count) in edges
                    .into_iter()
                    .flatten()
                    .map(|(target, count)| (target, *count))
                {
                    let (target_kind, target) = match target {
                        Target::Function(record) => (
                            CallTargetKind::Function,
                            Some(
                                graph
                                    .ids
                                    .get(record)
                                    .ok_or_else(|| {
                                        AnalyzeError::Analysis(format!(
                                            "{}: a call names a function that was not stored",
                                            stored.id
                                        ))
                                    })?
                                    .clone(),
                            ),
                        ),
                        Target::External(name) => (CallTargetKind::External, Some(name.clone())),
                        Target::Ambiguous(name) => (CallTargetKind::Ambiguous, Some(name.clone())),
                        Target::Indirect => (CallTargetKind::Indirect, None),
                    };
                    calls.push(CallRecord {
                        build_profile_id: profile.clone(),
                        target_kind,
                        target,
                        count,
                    });
                }
            }
            if !emit(FunctionCallValues {
                ordinal: stored.ordinal,
                path: stored.path.clone(),
                function: stored.function,
                values,
                calls,
            }) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// ADR-066 `RECURSIVE_CALL_COUNT`: the function's `E_COMPLEXITY`
    /// availability, else `incomplete_call_graph` when any unit of the profile
    /// is not complete, else `ambiguous_call_target` when reading each
    /// `ambiguous` edge as edges to all its definitions changes the value.
    fn recursive_call_count(
        &self,
        (certain, expanded): &Recursion,
        stored: &Stored,
        effective: (Availability, Option<UnavailableReason>),
        profile: usize,
        has_edges: bool,
    ) -> Result<Reading, AnalyzeError> {
        if let (availability, Some(reason)) = effective {
            return Ok(Reading::unavailable(availability, reason));
        }
        if self.partial[profile] {
            return Ok(Reading::unknown(UnavailableReason::IncompleteCallGraph));
        }
        if !has_edges {
            return Err(no_calls(&stored.id));
        }
        let record = (stored.file, stored.key.clone());
        let value = certain.get(&record).copied().unwrap_or(0);
        if value != expanded.get(&record).copied().unwrap_or(0) {
            return Ok(Reading::unknown(UnavailableReason::AmbiguousCallTarget));
        }
        Ok(Reading::available(value.into()))
    }

    /// ADR-046 `FAN_IN`, in the supplement's order.
    fn fan_in(
        &self,
        graph: &Graph,
        stored: &Stored,
        effective: (Availability, Option<UnavailableReason>),
        observed: Option<&Observed>,
    ) -> Result<Reading, AnalyzeError> {
        use Availability::{NotApplicable, NotAvailable, Unknown};
        use UnavailableReason::{MissingBuildProfile, UnmatchedFunction};
        match effective {
            (NotApplicable, reason)
            | (NotAvailable, reason @ Some(MissingBuildProfile))
            | (Unknown, reason @ Some(UnmatchedFunction)) => {
                return Ok(Reading::unavailable(
                    effective.0,
                    reason.expect("an unavailable value has a reason"),
                ));
            }
            _ => {}
        }
        let profile = graph.profile;
        // An error that withheld every unit's E leaves no calls: such a
        // unit is partial, so its callers may be missed as well.
        let external = match observed {
            Some(observed) => {
                // A duplicate name that no function calls leaves each
                // definition's FAN_IN 0 (ADR-046 supplement from the review).
                if observed.external_linkage && graph.ambiguous.contains(&observed.name) {
                    return Ok(Reading::unknown(UnavailableReason::AmbiguousCallTarget));
                }
                observed.external_linkage
            }
            None => false,
        };
        let complete = if external {
            !self.partial[profile]
        } else {
            !self.files[profile]
                .get(&stored.file)
                .is_some_and(|file| file.decided().partial)
        };
        if !complete {
            return Ok(Reading::unknown(UnavailableReason::IncompleteCallGraph));
        }
        if observed.is_none() {
            return Err(no_calls(&stored.id));
        }
        let record = (stored.file, stored.key.clone());
        Ok(Reading::available(
            graph.fan_in.get(&record).copied().unwrap_or(0).into(),
        ))
    }
}

/// ADR-067: the calls of a function whose callee's library name is in `apis`
/// (ADR-069 supplement: the direct calls the engine reports, `__builtin_`
/// functions included), with the availability of its `FAN_OUT`; where that is
/// a number but there is no list (`None`), `not_available/missing_api_list`.
fn api_calls(
    effective: (Availability, Option<UnavailableReason>),
    observed: Option<&Observed>,
    apis: Option<&BTreeSet<String>>,
) -> Result<Reading, AnalyzeError> {
    if let (availability, Some(reason)) = effective {
        return Ok(Reading::unavailable(availability, reason));
    }
    let Some(apis) = apis else {
        return Ok(Reading::unavailable(
            Availability::NotAvailable,
            UnavailableReason::MissingApiList,
        ));
    };
    let observed = observed.ok_or_else(|| {
        AnalyzeError::Analysis("the engine gave a compiled function without its calls".into())
    })?;
    let count = observed
        .named
        .iter()
        .filter(|(name, _)| apis.contains(*name))
        .map(|(_, count)| count)
        .sum::<i64>();
    Ok(Reading::available(count.into()))
}

fn no_calls(id: &str) -> AnalyzeError {
    AnalyzeError::Analysis(format!(
        "{id}: the engine gave a compiled function without its calls"
    ))
}

/// A profile's `RECURSIVE_CALL_COUNT` per function record as the graph is
/// written, and with every `ambiguous` edge expanded (ADR-066).
type Recursion<'a> = (HashMap<&'a Record, i64>, HashMap<&'a Record, i64>);

/// A node an edge points to (ADR-046 supplement).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Target {
    Function(Record),
    External(String),
    Ambiguous(String),
    Indirect,
}

/// One profile's call graph.
struct Graph {
    profile: usize,
    /// The external-linkage definitions of each name.
    definitions: HashMap<String, BTreeSet<Record>>,
    /// The names with two or more external-linkage definitions that some
    /// function of the profile calls (`ambiguous` edges).
    ambiguous: HashSet<String>,
    /// Each caller's edges.
    edges: HashMap<Record, Vec<(Target, i64)>>,
    /// The calls into each function.
    fan_in: HashMap<Record, i64>,
    /// The stored records' IDs.
    ids: HashMap<Record, String>,
}

impl Graph {
    /// The graph of the profile number `profile`. The calls the units observed
    /// become its edges and leave the ledger as they do, so the calls are
    /// never held twice (the ledger keeps what else it reads of a function:
    /// its name and linkage, and whether a unit was `partial`).
    fn new(ledger: &mut CallLedger, profile: usize) -> Self {
        let files = &mut ledger.files[profile];
        let mut definitions: HashMap<String, BTreeSet<Record>> = HashMap::new();
        for (&file, calls) in files.iter() {
            for (key, observed) in &calls.decided().functions {
                if observed.external_linkage {
                    definitions
                        .entry(observed.name.clone())
                        .or_default()
                        .insert((file, key.clone()));
                }
            }
        }
        let mut edges = HashMap::new();
        let mut fan_in: HashMap<Record, i64> = HashMap::new();
        let mut ambiguous = HashSet::new();
        for (&file, calls) in files.iter_mut() {
            for (key, observed) in &mut calls.decided_mut().functions {
                let direct = std::mem::take(&mut observed.direct);
                let indirect = std::mem::take(&mut observed.indirect);
                let mut targets: BTreeMap<Target, i64> = BTreeMap::new();
                for (callee, count) in direct {
                    let target = match callee {
                        Callee::Record(record) => Target::Function(record),
                        Callee::Name(name, true) => match definitions.get(&name) {
                            Some(records) if records.len() == 1 => {
                                Target::Function(records.first().expect("one definition").clone())
                            }
                            Some(records) if records.len() >= 2 => Target::Ambiguous(name),
                            _ => Target::External(name),
                        },
                        Callee::Name(name, false) => Target::External(name),
                    };
                    match &target {
                        Target::Function(record) => {
                            *fan_in.entry(record.clone()).or_default() += count;
                        }
                        Target::Ambiguous(name) => {
                            ambiguous.insert(name.clone());
                        }
                        Target::External(_) | Target::Indirect => {}
                    }
                    *targets.entry(target).or_default() += count;
                }
                if indirect > 0 {
                    targets.insert(Target::Indirect, indirect);
                }
                edges.insert((file, key.clone()), targets.into_iter().collect());
            }
        }
        let ids = ledger
            .stored
            .iter()
            .filter(|stored| stored.effective[profile].is_some())
            .map(|stored| ((stored.file, stored.key.clone()), stored.id.clone()))
            .collect();
        Self {
            profile,
            definitions,
            ambiguous,
            edges,
            fan_in,
            ids,
        }
    }
    /// ADR-066: the sum of the counts of each function's `function` edges to
    /// functions of its own strongly connected component (itself included).
    /// With `expand`, an `ambiguous` edge counts as an edge to every definition
    /// of its name.
    fn recursive_calls(&self, expand: bool) -> HashMap<&Record, i64> {
        let mut calls: Vec<(&Record, &Record, i64)> = Vec::new();
        for (caller, targets) in &self.edges {
            for (target, count) in targets.iter().map(|(target, count)| (target, *count)) {
                match target {
                    Target::Function(callee) => calls.push((caller, callee, count)),
                    Target::Ambiguous(name) if expand => {
                        for callee in self.definitions.get(name).into_iter().flatten() {
                            calls.push((caller, callee, count));
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut numbers: HashMap<&Record, usize> = HashMap::new();
        let mut nodes: Vec<&Record> = Vec::new();
        for &(from, to, _) in &calls {
            for record in [from, to] {
                numbers.entry(record).or_insert_with(|| {
                    nodes.push(record);
                    nodes.len() - 1
                });
            }
        }
        let mut successors = vec![Vec::new(); nodes.len()];
        for &(from, to, _) in &calls {
            successors[numbers[from]]
                .push(u32::try_from(numbers[to]).expect("fewer than 2^32 functions"));
        }
        let component = scc::components(&successors);
        let mut sums: HashMap<&Record, i64> = HashMap::new();
        for &(from, to, count) in &calls {
            if component[numbers[from]] == component[numbers[to]] {
                *sums.entry(from).or_default() += count;
            }
        }
        sums
    }
}
