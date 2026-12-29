//! ADR-062: per profile, the type dependency graph of the record entities:
//! an edge from a record to each record definition its members' types reach
//! through arrays and pointers. A member's target is known per unit (none
//! where the unit sees no definition), but whether a target is a record
//! entity, and the graph values, only once every file is stored, so
//! `TYPE_FAN_OUT`, `TYPE_FAN_IN` (record) and `TYPE_CYCLE_COUNT` (file) are
//! written then. The edges are not stored. What the units observed and the
//! stored records are in the work tables (ADR-072): the ledger keeps the
//! decision of a record's edges and the graph's integers.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use lcm_core::{Availability, EntityKind, FileSnapshot, MetricValue, Scope, UnavailableReason};
use lcm_cpp_bridge::{ProfileResult, RecordEffect};
use lcm_storage::{Scratch, TypeNode, TypePlace, TypeRecord, TypeStored};

use crate::analyze::{AnalyzeError, build_metric};
use crate::scc::components;
use crate::source_metrics::Reading;

/// A position a unit placed: (file ledger number, [line, column]); a
/// definition by its keyword, a member by its name.
type Place = TypePlace;

/// An availability and its reason, as a stored value states it.
type Status = (Availability, Option<UnavailableReason>);

/// The record targets the units of each profile observed.
pub(crate) struct TypeLedger {
    profiles: Vec<String>,
    /// By profile number: a unit could not be analyzed at all (ADR-091).
    lost: Vec<bool>,
}

/// The graph values of one stored file and its records.
pub(crate) struct FileTypeValues {
    pub(crate) ordinal: usize,
    pub(crate) path: String,
    /// `TYPE_CYCLE_COUNT` by profile.
    pub(crate) file: Vec<MetricValue>,
    /// (record index, its `TYPE_FAN_OUT` and `TYPE_FAN_IN` by profile).
    pub(crate) records: Vec<(usize, Vec<MetricValue>)>,
}

/// What one record's edges are in one profile.
enum FanOut {
    Targets(BTreeSet<u32>),
    Unavailable(Availability, UnavailableReason),
}

/// What a record's `TYPE_FAN_OUT` is in one profile.
enum Out {
    Count(u32),
    Unavailable(Availability, UnavailableReason),
}

/// What the graph of one profile decided, by integers: the records are the
/// nodes, in the order they are stored.
struct Graph {
    /// An edge may be missing where a record's targets are not known for a
    /// reason other than the profile not building it (ADR-062).
    incomplete: bool,
    out: Vec<Out>,
    fan_in: Vec<u32>,
    /// `TYPE_CYCLE_COUNT` of each stored file.
    cycles: Vec<u32>,
}

/// The availability of the stored value of `metric` in E in `profile`.
fn status_of(values: &[MetricValue], metric: &str, profile: &str) -> Option<Status> {
    values
        .iter()
        .find(|value| {
            value.metric_id == metric
                && value.scope == Scope::E
                && value.build_profile_id.as_deref() == Some(profile)
        })
        .map(|value| (value.availability, value.unavailable_reason))
}

fn reading_of(status: Status, what: &str) -> Result<Reading, AnalyzeError> {
    let reason = status.1.ok_or_else(|| {
        AnalyzeError::Analysis(format!("{what}: an unavailable value without a reason"))
    })?;
    Ok(Reading::unavailable(status.0, reason))
}

fn json<T: serde::Serialize>(value: &T) -> Result<Vec<u8>, AnalyzeError> {
    serde_json::to_vec(value).map_err(|err| AnalyzeError::Analysis(err.to_string()))
}

fn unjson<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, AnalyzeError> {
    serde_json::from_slice(bytes).map_err(|err| AnalyzeError::Analysis(err.to_string()))
}

impl TypeLedger {
    pub(crate) fn new(profiles: Vec<String>) -> Self {
        let lost = vec![false; profiles.len()];
        Self { profiles, lost }
    }

    /// A unit of profile number `profile` could not be analyzed at all
    /// (ADR-091): an edge of the profile's graph may be missing.
    pub(crate) fn lost_unit(&mut self, profile: usize) {
        self.lost[profile] = true;
    }

    /// The member targets one unit of profile number `profile` observed.
    /// `files` are its analyzed files as ledger numbers (its own file, then
    /// its headers; `None`: excluded, ADR-023, whose records are not
    /// entities), `nodes` the same with an excluded file's number too.
    pub(crate) fn observe_unit(
        &mut self,
        scratch: &Scratch,
        profile: usize,
        files: &[Option<u32>],
        nodes: &[u32],
        result: &ProfileResult,
    ) -> Result<(), AnalyzeError> {
        let profile = u32::try_from(profile).expect("fewer than 2^32 profiles");
        let unit_records = std::iter::once(result.records.as_ref())
            .chain(result.headers.iter().map(|header| header.records.as_ref()));
        let own = files.first().copied().flatten();
        for (at, records) in unit_records.enumerate() {
            let Some(Some(file)) = files.get(at).copied() else {
                continue;
            };
            // The main file read again as a header is decided by its unit.
            if at != 0 && Some(file) == own {
                continue;
            }
            // An error withheld the unit's E.
            let Some(records) = records else { continue };
            let placed = records
                .iter()
                .map(|record| TypeRecord {
                    position: record.position,
                    members: places(record, nodes)
                        .into_iter()
                        .map(|(member, targets)| (member, targets.into_iter().collect()))
                        .collect(),
                })
                .collect::<Vec<_>>();
            scratch.type_observe(profile, file, at == 0, &placed)?;
        }
        Ok(())
    }

    /// The file numbered `file` is stored.
    pub(crate) fn stored(
        &mut self,
        scratch: &Scratch,
        file: u32,
        snapshot: &FileSnapshot,
    ) -> Result<(), AnalyzeError> {
        if self.profiles.is_empty() {
            return Ok(());
        }
        let missing = |what: &str| {
            AnalyzeError::Analysis(format!("{}: no {what} in E for a profile", snapshot.path))
        };
        // `RECORD_TYPE_COUNT` in E by profile number.
        let counted: Vec<Status> = self
            .profiles
            .iter()
            .map(|profile| {
                status_of(&snapshot.values, "RECORD_TYPE_COUNT", profile)
                    .ok_or_else(|| missing("RECORD_TYPE_COUNT"))
            })
            .collect::<Result<_, _>>()?;
        // `TYPE_MEMBER_COUNT` in E by profile number, of each record.
        let members: Vec<Vec<u8>> = snapshot
            .records
            .iter()
            .map(|record| {
                let members: Vec<Status> = self
                    .profiles
                    .iter()
                    .map(|profile| {
                        status_of(&record.values, "TYPE_MEMBER_COUNT", profile)
                            .ok_or_else(|| missing("TYPE_MEMBER_COUNT"))
                    })
                    .collect::<Result<_, _>>()?;
                json(&members)
            })
            .collect::<Result<_, AnalyzeError>>()?;
        let records: Vec<TypeStored<'_>> = snapshot
            .records
            .iter()
            .zip(&members)
            .map(|(record, members)| TypeStored {
                id: &record.id,
                position: record.source_range.start,
                members,
            })
            .collect();
        scratch.type_store(file, &json(&counted)?, &records)?;
        Ok(())
    }

    /// Hand the values of every stored file and its records to `emit`, file by
    /// file, each as it is built: what the graphs of all the files decide is
    /// kept as integers, and a value record is made only when its file is
    /// handed over (the values of all the files are never held at once).
    /// `emit` gives `false` to stop; this gives whether every file was handed
    /// over.
    pub(crate) fn into_values(
        self,
        scratch: &Scratch,
        emit: &mut dyn FnMut(FileTypeValues) -> bool,
    ) -> Result<bool, AnalyzeError> {
        // The record entities, numbered in storing order.
        let node_of = scratch.type_node_index()?;
        let files = scratch.type_files()?;
        let node_count: usize = files.iter().map(|(_, records)| *records as usize).sum();
        let mut graphs = Vec::with_capacity(self.profiles.len());
        for number in 0..self.profiles.len() {
            let mut built = graph(scratch, number, &files, node_count, &node_of)?;
            built.incomplete |= self.lost[number];
            graphs.push(built);
        }
        let mut node = 0;
        for (at, (file, records)) in files.iter().enumerate() {
            let (ordinal, path) = scratch.stored_file(*file)?;
            let counted: Vec<Status> = unjson(&scratch.type_counted(at)?)?;
            let nodes = (node..node + *records as usize)
                .map(|node| scratch.type_node(node))
                .collect::<Result<Vec<_>, _>>()?;
            let members: Vec<Vec<Status>> = nodes
                .iter()
                .map(|record| unjson(&record.members))
                .collect::<Result<_, _>>()?;
            let graph_unknown = || Reading::unknown(UnavailableReason::IncompleteDependencyGraph);
            let mut file_values = Vec::with_capacity(self.profiles.len());
            let mut record_values: Vec<(usize, Vec<MetricValue>)> = nodes
                .iter()
                .map(|record| (record.index as usize, Vec::new()))
                .collect();
            for (number, profile) in self.profiles.iter().enumerate() {
                let graph = &graphs[number];
                let cycles = if graph.incomplete {
                    graph_unknown()
                } else {
                    match counted[number] {
                        (Availability::Available, _) => {
                            Reading::available(i64::from(graph.cycles[at]).into())
                        }
                        status => reading_of(status, &path)?,
                    }
                };
                file_values.push(build_metric(
                    "TYPE_CYCLE_COUNT",
                    Scope::I,
                    EntityKind::File,
                    &path,
                    Some(profile),
                    cycles,
                )?);
                for (k, (record, (_, values))) in nodes.iter().zip(&mut record_values).enumerate() {
                    let at_node = node + k;
                    let out_reading = match &graph.out[at_node] {
                        Out::Count(count) => Reading::available(i64::from(*count).into()),
                        Out::Unavailable(availability, reason) => {
                            Reading::unavailable(*availability, *reason)
                        }
                    };
                    let in_reading = if graph.incomplete {
                        graph_unknown()
                    } else {
                        match members[k][number] {
                            (Availability::Available, _) => {
                                Reading::available(i64::from(graph.fan_in[at_node]).into())
                            }
                            status => reading_of(status, &record.id)?,
                        }
                    };
                    for (metric, reading) in ["TYPE_FAN_OUT", "TYPE_FAN_IN"]
                        .into_iter()
                        .zip([out_reading, in_reading])
                    {
                        values.push(build_metric(
                            metric,
                            Scope::I,
                            EntityKind::Record,
                            &record.id,
                            Some(profile),
                            reading,
                        )?);
                    }
                }
            }
            node += *records as usize;
            if !emit(FileTypeValues {
                ordinal,
                path,
                file: file_values,
                records: record_values,
            }) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// The graph of profile number `profile` over the `node_count` stored records
/// of `files` (each with its number of records).
fn graph(
    scratch: &Scratch,
    profile: usize,
    files: &[(u32, u32)],
    node_count: usize,
    node_of: &HashMap<Place, u32>,
) -> Result<Graph, AnalyzeError> {
    let number = u32::try_from(profile).expect("fewer than 2^32 profiles");
    let mut out = Vec::with_capacity(node_count);
    let mut targets: Vec<Vec<u32>> = Vec::with_capacity(node_count);
    for node in 0..node_count {
        let record = scratch.type_node(node)?;
        let members: Vec<Status> = unjson(&record.members)?;
        match fan_out(scratch, number, &record, members[profile], node_of)? {
            FanOut::Targets(set) => {
                out.push(Out::Count(
                    u32::try_from(set.len()).expect("fewer than 2^32 targets"),
                ));
                targets.push(set.into_iter().collect());
            }
            FanOut::Unavailable(availability, reason) => {
                out.push(Out::Unavailable(availability, reason));
                targets.push(Vec::new());
            }
        }
    }
    // ADR-062: an edge may be missing where a record's targets are not known
    // for a reason other than the profile not building it.
    let incomplete = out.iter().any(|edges| {
        matches!(
            edges,
            Out::Unavailable(Availability::NotAvailable | Availability::Unknown, reason)
                if *reason != UnavailableReason::MissingBuildProfile
        )
    });
    let mut fan_in = vec![0u32; node_count];
    for (node, edges) in targets.iter().enumerate() {
        for &target in edges {
            if target as usize != node {
                fan_in[target as usize] += 1;
            }
        }
    }
    let component = components(&targets);
    let mut sizes = vec![0usize; node_count];
    for &part in &component {
        sizes[part as usize] += 1;
    }
    let mut cycles = Vec::with_capacity(files.len());
    let mut start = 0;
    for (_, records) in files {
        let mut cyclic = BTreeSet::new();
        let mut self_edges = 0u32;
        for node in start..start + *records as usize {
            let part = component[node];
            if sizes[part as usize] >= 2 {
                cyclic.insert(part);
            } else if targets[node].contains(&(node as u32)) {
                self_edges += 1;
            }
        }
        cycles.push(u32::try_from(cyclic.len()).expect("fewer than 2^32 cycles") + self_edges);
        start += *records as usize;
    }
    Ok(Graph {
        incomplete,
        out,
        fan_in,
        cycles,
    })
}

/// The members of `record` with their targets as ledger places.
fn places(record: &RecordEffect, nodes: &[u32]) -> BTreeMap<Place, BTreeSet<Place>> {
    let place = |[at, line, column]: [u32; 3]| (nodes[at as usize], [line, column]);
    let mut placed: BTreeMap<Place, BTreeSet<Place>> = BTreeMap::new();
    for target in &record.targets {
        placed
            .entry(place(target.member))
            .or_default()
            .insert(place(target.target));
    }
    placed
}

/// ADR-062 `TYPE_FAN_OUT` of `record` in profile number `profile`: available
/// as its `TYPE_MEMBER_COUNT` in E (`status`), decided by the file's own unit
/// or by every unit that read it; the union of its members' targets that are
/// record entities (`node_of`), unknown where units resolve one member to
/// different record entities.
fn fan_out(
    scratch: &Scratch,
    profile: u32,
    record: &TypeNode,
    status: Status,
    node_of: &HashMap<Place, u32>,
) -> Result<FanOut, AnalyzeError> {
    let (availability, reason) = status;
    if availability != Availability::Available {
        let reason = reason.ok_or_else(|| {
            AnalyzeError::Analysis(format!(
                "{}: an unavailable value without a reason",
                record.id
            ))
        })?;
        return Ok(FanOut::Unavailable(availability, reason));
    }
    let Some(members) = scratch.type_targets(profile, record.file, record.position)? else {
        return Err(AnalyzeError::Analysis(format!(
            "{}: {} has E without a unit that read it",
            scratch.path(record.file)?,
            record.id
        )));
    };
    let mut union = BTreeSet::new();
    for seen in members {
        // What each unit resolved the member to; a unit that sees a
        // definition that is no record entity resolves it to none.
        let resolved: Vec<BTreeSet<u32>> = seen
            .iter()
            .map(|targets| {
                targets
                    .iter()
                    .filter_map(|place| node_of.get(place).copied())
                    .collect()
            })
            .filter(|resolved: &BTreeSet<u32>| !resolved.is_empty())
            .collect();
        let differ = resolved.iter().any(|one| {
            resolved
                .iter()
                .any(|other| !one.is_subset(other) && !other.is_subset(one))
        });
        if differ {
            return Ok(FanOut::Unavailable(
                Availability::Unknown,
                UnavailableReason::TranslationUnitDependent,
            ));
        }
        union.extend(resolved.into_iter().flatten());
    }
    Ok(FanOut::Targets(union))
}
