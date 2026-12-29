//! ADR-046: one profile's function call graph, from the calls every unit of
//! the profile observed in the analyzed functions, and the values of a
//! function computed from it. A function's `FAN_IN` comes from every unit that
//! can call it, also units analyzed after its file was stored, so the edges and
//! `FAN_OUT`/`FAN_IN` are written once every unit has been analyzed. ADR-066:
//! `RECURSIVE_CALL_COUNT` is read from the same graph's strongly connected
//! components; ADR-075: `CALL_CHAIN_DEPTH` and `REALTIME_PATH_DEPTH` from the
//! longest paths of the same graph; ADR-078: `STACK_PATH_ESTIMATE` from the
//! same paths and each function's `STACK_ALLOCATION_ESTIMATE`.
//!
//! ADR-072: the units' observations are not held here. Each unit's observation
//! of a function is a content kept once in the analysis's work tables
//! (`lcm_storage::Scratch`); this ledger keeps only what the rules decide with:
//! the profiles, the lists of names and the stored files' numbers. The graph's
//! targets, `FAN_IN` and the counts of calls to the listed names are decided by
//! the work tables' queries ([`Scratch::resolve_calls`]); the values, their
//! availability and the order of the edges are decided here.

use std::collections::{BTreeMap, BTreeSet};

use lcm_core::{
    Availability, CallRecord, CallTargetKind, EntityKind, FunctionSnapshot, MetricValue, Scope,
    UnavailableReason,
};
use lcm_cpp_bridge::{
    CalleeRecord, ClangDefinition, FunctionCalls, ProfileResult, ProfileStatus, SourceEffect,
    WrittenBraces,
};
use lcm_storage::{
    CallContent, CallTarget, Callee as StoredCallee, FunctionAt, ObservedFunction, Scratch,
    StoredFunction, TargetKind,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::analyze::{AnalyzeError, build_metric};
use crate::config::Embedded;
use crate::findings::library_name;
use crate::scc;
use crate::source_metrics::Reading;
use crate::unseen::UnseenReads;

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

impl FunctionKey {
    /// The key as the work tables hold it. Compared as bytes it orders as the
    /// keys do: the variants in their order, then their fields, each number
    /// big-endian and the name last.
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        match self {
            Self::Source(index) => {
                bytes.push(0);
                bytes.extend(index.to_be_bytes());
            }
            Self::Written(braces) => {
                bytes.push(1);
                for number in [braces.open, braces.close].into_iter().flatten() {
                    bytes.extend(number.to_be_bytes());
                }
            }
            Self::Unit(index) => {
                bytes.push(2);
                bytes.extend(index.to_be_bytes());
            }
            Self::Generated { start, name } => {
                bytes.push(3);
                for number in start {
                    bytes.extend(number.to_be_bytes());
                }
                bytes.extend(name.as_bytes());
            }
        }
        bytes
    }
}

/// Count `count` calls to `to` in `calls`, kept in the order of the callees.
fn add_calls<T: Ord>(calls: &mut Vec<(T, i64)>, to: T, count: i64) {
    match calls.binary_search_by(|(callee, _)| callee.cmp(&to)) {
        Ok(at) => calls[at].1 += count,
        Err(at) => calls.insert(at, (to, count)),
    }
}

/// The calls the units of each profile observed in the analyzed files, whose
/// observations are in the work tables.
pub(crate) struct CallLedger {
    profiles: Vec<String>,
    /// By profile: a unit of the profile is `partial`.
    partial: Vec<bool>,
    /// The ledger numbers of the files that have stored functions, in the
    /// order they were stored.
    stored: Vec<u32>,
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

/// One function of a unit's result: its key, what Clang says of its definitions
/// and its calls.
pub(crate) type UnitFunction<'a> = (FunctionKey, &'a [ClangDefinition], &'a FunctionCalls);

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
                function.definitions.as_slice(),
                function.calls.as_ref()?,
            ))
        });
    let only = effective_only
        .iter()
        .enumerate()
        .map(move |(index, function)| {
            (
                only_key(function, index, main),
                function.definitions.as_slice(),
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
            // Braces from a macro expansion: one definition (ADR-083).
            name: function.definitions[0].name.clone(),
        },
    }
}

fn number(index: usize) -> u32 {
    u32::try_from(index).expect("fewer than 2^32 functions")
}

/// An availability and its reason, as a stored value has them.
type Judged = (Availability, Option<UnavailableReason>);

/// What the ledger keeps of a stored function in a profile it has an
/// `E_COMPLEXITY` value in.
#[derive(Clone, Serialize, Deserialize)]
struct Built {
    /// The availability of its `E_COMPLEXITY`.
    effective: Judged,
    /// ADR-075: `None` when ADR-068 judges it a handler, else the
    /// availability of its `ISR_COMPLEXITY` (`not_applicable`, or why the
    /// judgement or the compilation is not known).
    not_handler: Option<Judged>,
    /// ADR-078: its `STACK_ALLOCATION_ESTIMATE`.
    frame: Frame,
}

/// ADR-078: what the paths read of a function's `STACK_ALLOCATION_ESTIMATE`.
#[derive(Clone, Serialize, Deserialize)]
enum Frame {
    Bytes {
        bytes: i64,
        /// The ids of the evidence inputs the number is from.
        inputs: Vec<u32>,
    },
    Unavailable(Availability, UnavailableReason),
}

/// What the ledger keeps of a stored function, by profile number; a profile
/// it has no `E_COMPLEXITY` value in has none.
type Effective = Vec<Option<Built>>;

/// ADR-072: the contents hashed are the normalized observations; the encoding
/// below must tell two different observations apart.
fn content_hash(indirect: i64, direct: &[(Callee, i64)], named: &BTreeMap<&str, i64>) -> [u8; 32] {
    fn text(hash: &mut Sha256, text: &[u8]) {
        hash.update((text.len() as u64).to_be_bytes());
        hash.update(text);
    }
    let mut hash = Sha256::new();
    hash.update(indirect.to_be_bytes());
    hash.update((direct.len() as u64).to_be_bytes());
    for (callee, count) in direct {
        match callee {
            Callee::Record((file, key)) => {
                hash.update([0]);
                hash.update(file.to_be_bytes());
                text(&mut hash, &key.encode());
            }
            Callee::Name(name, external) => {
                hash.update([1]);
                text(&mut hash, name.as_bytes());
                hash.update([u8::from(*external)]);
            }
        }
        hash.update(count.to_be_bytes());
    }
    hash.update((named.len() as u64).to_be_bytes());
    for (name, count) in named {
        text(&mut hash, name.as_bytes());
        hash.update(count.to_be_bytes());
    }
    hash.finalize().into()
}

impl CallLedger {
    pub(crate) fn new(profiles: Vec<String>, embedded: &Embedded) -> Self {
        let count = profiles.len();
        Self {
            profiles,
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

    /// A unit of profile number `profile` that could not be analyzed at all
    /// (ADR-091): the profile is as one with a `partial` unit.
    pub(crate) fn lost_unit(&mut self, profile: usize) {
        self.partial[profile] = true;
    }

    /// The calls one unit of profile number `profile` observed. `files` are
    /// its analyzed files as ledger numbers (its own file, then its headers;
    /// `None`: excluded, ADR-023). An error that withheld the unit's E leaves
    /// no calls.
    pub(crate) fn observe_unit(
        &mut self,
        scratch: &Scratch,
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
            // A function of an excluded file is not an analyzed function.
            let Some(file) = files[record.file as usize] else {
                return Callee::Name(name.to_owned(), external);
            };
            let key = if record.effective_only {
                unit_files[record.file as usize].0[record.index as usize].clone()
            } else {
                FunctionKey::Source(record.index)
            };
            Callee::Record((file, key))
        };
        let profile_number = u32::try_from(profile).expect("fewer than 2^32 profiles");
        for (at, (file, (_, functions))) in files.iter().zip(&unit_files).enumerate() {
            // The calls of an excluded file's functions are not recorded.
            let Some(file) = *file else { continue };
            // A file that is a unit of the profile takes its record from that
            // unit only (ADR-024), so its calls do too.
            let own = at == 0;
            scratch.observe_call_file(profile_number, file, own, partial)?;
            for (key, definitions, calls) in functions {
                let mut direct: Vec<(Callee, i64)> = Vec::with_capacity(calls.direct.len());
                for call in &calls.direct {
                    let to = match &call.record {
                        Some(record) => callee(record, &call.name, call.external_linkage),
                        None => Callee::Name(call.name.clone(), call.external_linkage),
                    };
                    add_calls(&mut direct, to, call.count);
                }
                let mut named: BTreeMap<&str, i64> = BTreeMap::new();
                for site in &calls.sites {
                    *named.entry(library_name(&site.name)).or_default() += site.count;
                }
                let hash = content_hash(calls.indirect, &direct, &named);
                let encoded = key.encode();
                // ADR-046: a header function's edges are summed across units,
                // as the number of units that gave each content.
                scratch.observe_call_function(
                    &FunctionAt {
                        profile: profile_number,
                        file,
                        own,
                        key: &encoded,
                    },
                    definitions
                        .iter()
                        .map(|one| (one.name.as_str(), !one.internal_linkage)),
                    &hash,
                    || CallContent {
                        indirect: calls.indirect,
                        calls: direct
                            .iter()
                            .map(|(callee, count)| {
                                let callee = match callee {
                                    Callee::Record((file, key)) => StoredCallee::Record {
                                        file: *file,
                                        key: key.encode(),
                                    },
                                    Callee::Name(name, external) => StoredCallee::Name {
                                        name: name.clone(),
                                        external: *external,
                                    },
                                };
                                (callee, *count)
                            })
                            .collect(),
                        named: named
                            .iter()
                            .map(|(name, count)| ((*name).to_owned(), *count))
                            .collect(),
                    },
                )?;
            }
        }
        Ok(())
    }

    /// The file numbered `file` is stored with `functions`, whose keys are
    /// `keys`.
    pub(crate) fn stored(
        &mut self,
        scratch: &Scratch,
        file: u32,
        functions: &[FunctionSnapshot],
        keys: &[FunctionKey],
    ) -> Result<(), AnalyzeError> {
        if self.profiles.is_empty() || functions.is_empty() {
            return Ok(());
        }
        for (index, (function, key)) in functions.iter().zip(keys).enumerate() {
            let effective: Effective = self
                .profiles
                .iter()
                .map(|profile| kept(function, profile))
                .collect::<Result<_, _>>()?;
            let built: Vec<u8> = effective
                .iter()
                .map(|one| u8::from(one.is_some()))
                .collect();
            let effective = serde_json::to_vec(&effective)
                .map_err(|err| AnalyzeError::Analysis(err.to_string()))?;
            scratch.store_function(
                file,
                &StoredFunction {
                    position: index,
                    key: &key.encode(),
                    id: &function.id,
                    built: &built,
                    effective: &effective,
                },
            )?;
        }
        self.stored.push(file);
        Ok(())
    }

    /// Hand the edges and values of every stored function to `emit`, function
    /// by function, each as it is built (the values of all the functions are
    /// never held at once). `emit` gives `false` to stop; this gives whether
    /// every function was handed over.
    pub(crate) fn into_values(
        self,
        scratch: &Scratch,
        unseen: &UnseenReads,
        emit: &mut dyn FnMut(FunctionCallValues) -> bool,
    ) -> Result<bool, AnalyzeError> {
        let count = u32::try_from(self.profiles.len()).expect("fewer than 2^32 profiles");
        scratch.resolve_calls(count, &self.heap_apis, self.blocking_apis.as_ref())?;
        // ADR-066: by profile number, each function's `RECURSIVE_CALL_COUNT`
        // as the graph is written and with every `ambiguous` edge expanded,
        // by the function's number in the graph.
        let recursion: Vec<Recursion> = (0..count)
            .map(|profile| {
                Ok((
                    recursive_calls(scratch, profile, false)?,
                    recursive_calls(scratch, profile, true)?,
                ))
            })
            .collect::<Result<_, AnalyzeError>>()?;
        // ADR-075, ADR-078: by profile number, the longest and the deepest
        // path of each function in the graph.
        let paths: Vec<Vec<Paths>> = (0..count)
            .map(|profile| call_paths(scratch, profile))
            .collect::<Result<_, AnalyzeError>>()?;
        for &file in &self.stored {
            let (ordinal, path) = scratch.stored_file(file)?;
            for stored in scratch.stored_functions(file)? {
                let effective: Effective = serde_json::from_slice(&stored.effective)
                    .map_err(|err| AnalyzeError::Analysis(err.to_string()))?;
                let mut values = Vec::new();
                let mut calls = Vec::new();
                for (number, profile) in self.profiles.iter().enumerate() {
                    let Some(built) = &effective[number] else {
                        continue;
                    };
                    let effective = built.effective;
                    let profile_number = number as u32;
                    let observed = scratch.observed_function(profile_number, file, &stored.key)?;
                    let mut targets = scratch.call_targets(profile_number, file, &stored.key)?;
                    // The order the edges are written in (ADR-046 supplement).
                    targets.sort_by(|a, b| {
                        (a.kind, a.file, &a.key, &a.name).cmp(&(b.kind, b.file, &b.key, &b.name))
                    });
                    let fan_out = match effective {
                        (Availability::Available, _) => {
                            if observed.is_none() {
                                return Err(no_calls(&stored.id));
                            }
                            Reading::available(
                                (targets
                                    .iter()
                                    .filter(|target| target.kind != TargetKind::Indirect)
                                    .count() as i64)
                                    .into(),
                            )
                        }
                        (availability, reason) => Reading::unavailable(
                            availability,
                            reason.expect("an unavailable value has a reason"),
                        ),
                    };
                    let fan_in = self.fan_in(
                        scratch,
                        unseen,
                        profile_number,
                        file,
                        &stored.key,
                        &stored.id,
                        effective,
                        observed.as_ref(),
                    )?;
                    let recursive = self.recursive_call_count(
                        &recursion[number],
                        &stored.id,
                        effective,
                        number,
                        observed.as_ref(),
                    )?;
                    let heap = api_calls(effective, observed.as_ref(), true, |one| one.heap)?;
                    let blocking = api_calls(
                        effective,
                        observed.as_ref(),
                        self.blocking_apis.is_some(),
                        |one| one.blocking,
                    )?;
                    let (depth, stack) = self.path_values(
                        &paths[number],
                        &stored.id,
                        built,
                        number,
                        observed.as_ref(),
                        &targets,
                    )?;
                    // ADR-075: a handler's depth, else its judgement's.
                    let realtime = match built.not_handler {
                        None => depth.clone(),
                        Some((availability, reason)) => Reading::unavailable(
                            availability,
                            reason.expect("an unavailable value has a reason"),
                        ),
                    };
                    for (metric, reading) in [
                        ("FAN_OUT", fan_out),
                        ("FAN_IN", fan_in),
                        ("RECURSIVE_CALL_COUNT", recursive),
                        ("HEAP_API_COUNT", heap),
                        ("BLOCKING_CALL_COUNT", blocking),
                        ("CALL_CHAIN_DEPTH", depth),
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
                    values.push(build_metric(
                        "REALTIME_PATH_DEPTH",
                        Scope::Emb,
                        EntityKind::Function,
                        &stored.id,
                        Some(profile),
                        realtime,
                    )?);
                    let (stack, inputs) = stack;
                    let mut stack = build_metric(
                        "STACK_PATH_ESTIMATE",
                        Scope::Ext,
                        EntityKind::Function,
                        &stored.id,
                        Some(profile),
                        stack,
                    )?;
                    stack.estimated = stack.availability == Availability::Available;
                    stack.evidence_inputs = inputs;
                    values.push(stack);
                    for target in targets {
                        calls.push(call_record(scratch, profile, number, &stored.id, target)?);
                    }
                }
                if !emit(FunctionCallValues {
                    ordinal,
                    path: path.clone(),
                    function: stored.position,
                    values,
                    calls,
                }) {
                    return Ok(false);
                }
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
        id: &str,
        effective: Judged,
        profile: usize,
        observed: Option<&ObservedFunction>,
    ) -> Result<Reading, AnalyzeError> {
        if let (availability, Some(reason)) = effective {
            return Ok(Reading::unavailable(availability, reason));
        }
        if self.partial[profile] {
            return Ok(Reading::unknown(UnavailableReason::IncompleteCallGraph));
        }
        let Some(observed) = observed else {
            return Err(no_calls(id));
        };
        let at = |sums: &[i64]| {
            observed
                .node
                .map_or(0, |node| sums.get(node as usize).copied().unwrap_or(0))
        };
        let value = at(certain);
        if value != at(expanded) {
            return Ok(Reading::unknown(UnavailableReason::AmbiguousCallTarget));
        }
        Ok(Reading::available(value.into()))
    }

    /// ADR-075 `CALL_CHAIN_DEPTH` and ADR-078 `STACK_PATH_ESTIMATE` (with its
    /// evidence inputs). The depth: the function's `E_COMPLEXITY`
    /// availability, else `incomplete_call_graph` when any unit of the profile
    /// is not complete, else its depth in the graph (`paths`, by node). The
    /// stack: the function's own frame's availability, else the same. A
    /// function that is no end of a `function` edge reaches only itself, so
    /// its own edges (`targets`) and frame decide.
    fn path_values(
        &self,
        paths: &[Paths],
        id: &str,
        built: &Built,
        profile: usize,
        observed: Option<&ObservedFunction>,
        targets: &[CallTarget],
    ) -> Result<(Reading, (Reading, Vec<u32>)), AnalyzeError> {
        // Without an E there is no frame either (ADR-074), so the frame's
        // reading is E's.
        let own_frame = match built.frame {
            Frame::Bytes { .. } => None,
            Frame::Unavailable(availability, reason) => {
                Some(Reading::unavailable(availability, reason))
            }
        };
        let both = |depth: Reading, stack: (Reading, Vec<u32>)| {
            let stack = own_frame.map_or(stack, |own| (own, Vec::new()));
            (depth, stack)
        };
        if let (availability, Some(reason)) = built.effective {
            let reading = Reading::unavailable(availability, reason);
            return Ok(both(reading.clone(), (reading, Vec::new())));
        }
        if self.partial[profile] {
            let reading = Reading::unknown(UnavailableReason::IncompleteCallGraph);
            return Ok(both(reading.clone(), (reading, Vec::new())));
        }
        let Some(observed) = observed else {
            return Err(no_calls(id));
        };
        let own;
        let found = match observed.node {
            Some(node) => paths
                .get(node as usize)
                .ok_or_else(|| AnalyzeError::Analysis(format!("{id}: no node {node}")))?,
            None => {
                let mut reach = Reach::default();
                for target in targets {
                    reach.own(target.kind);
                }
                reach.frame(&built.frame)?;
                own = reach.paths();
                &own
            }
        };
        let depth = match found.depth {
            Ok(edges) => Reading::available(edges.into()),
            Err(reason) => Reading::unknown(reason),
        };
        let stack = match &found.stack {
            Frame::Bytes { bytes, inputs } => (Reading::available((*bytes).into()), inputs.clone()),
            Frame::Unavailable(availability, reason) => {
                (Reading::unavailable(*availability, *reason), Vec::new())
            }
        };
        Ok(both(depth, stack))
    }

    /// ADR-046 `FAN_IN`, in the supplement's order.
    #[allow(clippy::too_many_arguments)]
    fn fan_in(
        &self,
        scratch: &Scratch,
        unseen: &UnseenReads,
        profile: u32,
        file: u32,
        key: &[u8],
        id: &str,
        effective: Judged,
        observed: Option<&ObservedFunction>,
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
        // An error that withheld every unit's E leaves no calls: such a
        // unit is partial, so its callers may be missed as well.
        let external = match observed {
            Some(observed) => {
                // A duplicate name that no function calls leaves each
                // definition's FAN_IN 0 (ADR-046 supplement from the review).
                if observed.external && observed.ambiguous {
                    return Ok(Reading::unknown(UnavailableReason::AmbiguousCallTarget));
                }
                observed.external
            }
            None => false,
        };
        let complete = if external {
            !self.partial[profile as usize]
        } else {
            // ADR-093: a caller in a header may be in a unit that did not
            // record it.
            !scratch.call_file_partial(profile, file)?
                && unseen.of(profile as usize, file).is_none()
        };
        if !complete {
            return Ok(Reading::unknown(UnavailableReason::IncompleteCallGraph));
        }
        if observed.is_none() {
            return Err(no_calls(id));
        }
        Ok(Reading::available(
            scratch.call_fan_in(profile, file, key)?.into(),
        ))
    }
}

/// The stored form of one edge of the function `id` in profile number
/// `number`.
fn call_record(
    scratch: &Scratch,
    profile: &str,
    number: usize,
    id: &str,
    target: CallTarget,
) -> Result<CallRecord, AnalyzeError> {
    let (target_kind, name) = match target.kind {
        TargetKind::Function => {
            let found = scratch
                .stored_built_id(number, target.file, &target.key)?
                .ok_or_else(|| {
                    AnalyzeError::Analysis(format!(
                        "{id}: a call names a function that was not stored"
                    ))
                })?;
            (CallTargetKind::Function, Some(found))
        }
        TargetKind::External => (CallTargetKind::External, Some(target.name)),
        TargetKind::Ambiguous => (CallTargetKind::Ambiguous, Some(target.name)),
        TargetKind::Indirect => (CallTargetKind::Indirect, None),
    };
    Ok(CallRecord {
        build_profile_id: profile.to_owned(),
        target_kind,
        target: name,
        count: target.count,
    })
}

/// ADR-067: the calls of a function whose callee's library name is in the list
/// (ADR-069 supplement: the direct calls the engine reports, `__builtin_`
/// functions included), with the availability of its `FAN_OUT`; where that is
/// a number but there is no list (`listed` is false),
/// `not_available/missing_api_list`.
fn api_calls(
    effective: (Availability, Option<UnavailableReason>),
    observed: Option<&ObservedFunction>,
    listed: bool,
    count: fn(&ObservedFunction) -> i64,
) -> Result<Reading, AnalyzeError> {
    if let (availability, Some(reason)) = effective {
        return Ok(Reading::unavailable(availability, reason));
    }
    if !listed {
        return Ok(Reading::unavailable(
            Availability::NotAvailable,
            UnavailableReason::MissingApiList,
        ));
    }
    let observed = observed.ok_or_else(|| {
        AnalyzeError::Analysis("a compiled function has no calls in the work tables".into())
    })?;
    Ok(Reading::available(count(observed).into()))
}

fn no_calls(id: &str) -> AnalyzeError {
    AnalyzeError::Analysis(format!(
        "{id}: a compiled function has no calls in the work tables"
    ))
}

/// A profile's `RECURSIVE_CALL_COUNT` by the function's number in the graph as
/// the graph is written, and with every `ambiguous` edge expanded (ADR-066).
type Recursion = (Vec<i64>, Vec<i64>);

/// ADR-066: the sum of the counts of each function's `function` edges to
/// functions of its own strongly connected component (itself included), by
/// the function's number in the graph. With `expand`, an `ambiguous` edge
/// counts as an edge to every definition of its name.
fn recursive_calls(
    scratch: &Scratch,
    profile: u32,
    expand: bool,
) -> Result<Vec<i64>, AnalyzeError> {
    let mut calls: Vec<(u32, u32, i64)> = Vec::new();
    let nodes = scratch.call_graph(profile, expand, &mut |from, to, count| {
        calls.push((from, to, count));
    })?;
    let mut successors = vec![Vec::new(); nodes];
    for &(from, to, _) in &calls {
        successors[from as usize].push(to);
    }
    let component = scc::components(&successors);
    let mut sums = vec![0i64; nodes];
    for &(from, to, count) in &calls {
        if component[from as usize] == component[to as usize] {
            sums[from as usize] += count;
        }
    }
    Ok(sums)
}

/// What the ledger keeps of `function` in `profile`: nothing where it has no
/// `E_COMPLEXITY` value there.
fn kept(function: &FunctionSnapshot, profile: &str) -> Result<Option<Built>, AnalyzeError> {
    let value_of = |metric: &str| {
        function.values.iter().find(|value| {
            value.metric_id == metric && value.build_profile_id.as_deref() == Some(profile)
        })
    };
    let Some(effective) = value_of("E_COMPLEXITY") else {
        return Ok(None);
    };
    let handler = function
        .isr_evidence
        .iter()
        .any(|evidence| evidence.build_profile_id == profile);
    let not_handler = if handler {
        None
    } else {
        let judged = value_of("ISR_COMPLEXITY").ok_or_else(|| {
            AnalyzeError::Analysis(format!(
                "{}: E_COMPLEXITY without ISR_COMPLEXITY",
                function.id
            ))
        })?;
        if judged.availability == Availability::Available {
            return Err(AnalyzeError::Analysis(format!(
                "{}: an ISR_COMPLEXITY value without its evidence",
                function.id
            )));
        }
        Some((judged.availability, judged.unavailable_reason))
    };
    let frame = value_of("STACK_ALLOCATION_ESTIMATE")
        .and_then(|value| match (&value.value, value.unavailable_reason) {
            (Some(bytes), None) => Some(Frame::Bytes {
                bytes: bytes.as_i64()?,
                inputs: value.evidence_inputs.clone(),
            }),
            (None, Some(reason)) => Some(Frame::Unavailable(value.availability, reason)),
            _ => None,
        })
        .ok_or_else(|| {
            AnalyzeError::Analysis(format!(
                "{}: E_COMPLEXITY without a STACK_ALLOCATION_ESTIMATE",
                function.id
            ))
        })?;
    Ok(Some(Built {
        effective: (effective.availability, effective.unavailable_reason),
        not_handler,
        frame,
    }))
}

/// A function's paths in the graph.
#[derive(Clone)]
struct Paths {
    /// ADR-075: the longest path in edges, or the first of the rules 3 to 5
    /// that leaves the function without one.
    depth: Result<i64, UnavailableReason>,
    /// ADR-078: the deepest stack along a path. The rule 1 (the function's
    /// own frame) is not decided here.
    stack: Frame,
}

/// What the functions a function reaches by `function` edges (itself
/// included) have, its longest path (ADR-075) and its deepest stack (ADR-078).
#[derive(Clone, Default)]
struct Reach {
    ambiguous: bool,
    recursive: bool,
    indirect: bool,
    edges: i64,
    external: bool,
    /// The frames that are not known, by the kinds of ADR-078's rule 4.
    unbounded: bool,
    missing: bool,
    incomplete: bool,
    /// The most bytes of a path; meaningful, like `inputs`, where every frame
    /// and every edge is known.
    bytes: i64,
    inputs: BTreeSet<u32>,
}

impl Reach {
    /// The function itself has an edge of `kind`; an `external` one is a
    /// path of one edge, to a leaf.
    fn own(&mut self, kind: TargetKind) {
        match kind {
            TargetKind::Function => {}
            TargetKind::External => {
                self.edges = self.edges.max(1);
                self.external = true;
            }
            TargetKind::Ambiguous => self.ambiguous = true,
            TargetKind::Indirect => self.indirect = true,
        }
    }

    /// The function has a `function` edge to one that reaches `callee`.
    fn call(&mut self, callee: &Self) {
        self.ambiguous |= callee.ambiguous;
        self.recursive |= callee.recursive;
        self.indirect |= callee.indirect;
        self.edges = self.edges.max(callee.edges + 1);
        self.external |= callee.external;
        self.unbounded |= callee.unbounded;
        self.missing |= callee.missing;
        self.incomplete |= callee.incomplete;
        self.bytes = self.bytes.max(callee.bytes);
        self.inputs.extend(&callee.inputs);
    }

    /// The function's own frame, below those of all its callees.
    fn frame(&mut self, frame: &Frame) -> Result<(), AnalyzeError> {
        match frame {
            Frame::Bytes { bytes, inputs } => {
                self.bytes = self.bytes.checked_add(*bytes).ok_or_else(|| {
                    AnalyzeError::Analysis("the stack along a call path is out of range".into())
                })?;
                self.inputs.extend(inputs);
            }
            Frame::Unavailable(_, UnavailableReason::UnboundedDynamicStack) => {
                self.unbounded = true;
            }
            Frame::Unavailable(_, UnavailableReason::MissingEvidence) => self.missing = true,
            Frame::Unavailable(..) => self.incomplete = true,
        }
        Ok(())
    }

    /// ADR-075's rules 3 to 6 in their order.
    fn depth(&self) -> Result<i64, UnavailableReason> {
        if self.ambiguous {
            Err(UnavailableReason::AmbiguousCallTarget)
        } else if self.recursive {
            Err(UnavailableReason::RecursiveCallPath)
        } else if self.indirect {
            Err(UnavailableReason::IndirectCallPath)
        } else {
            Ok(self.edges)
        }
    }

    /// ADR-078's rules 2 to 4: why there is no number of bytes.
    fn no_stack(&self) -> Option<(Availability, UnavailableReason)> {
        use Availability::{NotAvailable, Unknown};
        if let Err(reason) = self.depth() {
            Some((Unknown, reason))
        } else if self.external {
            Some((Unknown, UnavailableReason::ExternalCallPath))
        } else if self.unbounded {
            Some((Unknown, UnavailableReason::UnboundedDynamicStack))
        } else if self.missing {
            Some((NotAvailable, UnavailableReason::MissingEvidence))
        } else if self.incomplete {
            Some((Unknown, UnavailableReason::IncompleteStackEvidence))
        } else {
            None
        }
    }

    fn paths(&self) -> Paths {
        Paths {
            depth: self.depth(),
            stack: match self.no_stack() {
                Some((availability, reason)) => Frame::Unavailable(availability, reason),
                None => Frame::Bytes {
                    bytes: self.bytes,
                    inputs: self.inputs.iter().copied().collect(),
                },
            },
        }
    }
}

/// ADR-075, ADR-078: each function's paths in the profile's graph as it is
/// written (ADR-066's `function` edges), by its number in the graph. A
/// function in a recursive component (two or more functions, or a call to
/// itself) reaches a cycle; the components are taken in their numbers' order,
/// each after the ones it reaches.
fn call_paths(scratch: &Scratch, profile: u32) -> Result<Vec<Paths>, AnalyzeError> {
    let mut edges: Vec<(u32, u32)> = Vec::new();
    let nodes = scratch.call_graph(profile, false, &mut |from, to, _| edges.push((from, to)))?;
    let mut successors = vec![Vec::new(); nodes];
    for &(from, to) in &edges {
        successors[from as usize].push(to);
    }
    let mut own = vec![Reach::default(); nodes];
    scratch.call_node_kinds(profile, &mut |node, kind| own[node as usize].own(kind))?;
    let mut frames: Vec<Option<Frame>> = vec![None; nodes];
    scratch.call_node_functions(profile, &mut |node, effective| {
        let mut effective: Effective = serde_json::from_slice(effective)
            .map_err(|err| lcm_storage::Error::Corrupt(err.to_string()))?;
        frames[node as usize] = effective[profile as usize].take().map(|built| built.frame);
        Ok(())
    })?;
    let component = scc::components(&successors);
    let count = component.iter().max().map_or(0, |last| *last as usize + 1);
    let mut members = vec![Vec::new(); count];
    for (node, &number) in component.iter().enumerate() {
        members[number as usize].push(node);
    }
    let mut reach = vec![Reach::default(); count];
    for (number, nodes) in members.iter().enumerate() {
        let mut found = Reach {
            recursive: nodes.len() > 1,
            ..Reach::default()
        };
        for &node in nodes {
            let mine = &own[node];
            found.ambiguous |= mine.ambiguous;
            found.indirect |= mine.indirect;
            found.external |= mine.external;
            found.edges = found.edges.max(mine.edges);
            for &callee in &successors[node] {
                let to = component[callee as usize] as usize;
                if to == number {
                    found.recursive = true;
                } else {
                    found.call(&reach[to]);
                }
            }
        }
        // A recursive component has no number of bytes, whatever its frames.
        if !found.recursive {
            for &node in nodes {
                match &frames[node] {
                    Some(frame) => found.frame(frame)?,
                    // Not stored in the profile: no value reads it, and a
                    // stored caller of it is an error (`call_record`).
                    None => found.incomplete = true,
                }
            }
        }
        // Nor do its callers then, so its inputs are read no more.
        if found.no_stack().is_some() {
            found.bytes = 0;
            found.inputs = BTreeSet::new();
        }
        reach[number] = found;
    }
    let paths: Vec<Paths> = reach.iter().map(Reach::paths).collect();
    Ok(component
        .iter()
        .map(|&number| paths[number as usize].clone())
        .collect())
}
