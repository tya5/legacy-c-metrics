//! ADR-062: per profile, the type dependency graph of the record entities:
//! an edge from a record to each record definition its members' types reach
//! through arrays and pointers. A member's target is known per unit (none
//! where the unit sees no definition), but whether a target is a record
//! entity, and the graph values, only once every file is stored, so
//! `TYPE_FAN_OUT`, `TYPE_FAN_IN` (record) and `TYPE_CYCLE_COUNT` (file) are
//! written then. The edges are not stored.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use lcm_core::{Availability, EntityKind, FileSnapshot, MetricValue, Scope, UnavailableReason};
use lcm_cpp_bridge::{ProfileResult, RecordEffect};

use crate::analyze::{AnalyzeError, build_metric};
use crate::scc::components;
use crate::source_metrics::Reading;

/// A position a unit placed: (file ledger number, [line, column]); a
/// definition by its keyword, a member by its name.
type Place = (u32, [u32; 2]);

/// The members of one record with a visible definition: each member's
/// targets as each unit saw them, distinct (one target per member, except
/// for members a macro expansion names together).
type Members = BTreeMap<Place, BTreeSet<BTreeSet<Place>>>;

/// The members of the records of one file in one profile, by the keyword
/// position of each record: as its own unit saw them (ADR-024: a unit decides
/// its own file), or as the units that read it as a header did.
#[derive(Default)]
struct FileTargets {
    own: Option<BTreeMap<[u32; 2], Members>>,
    read: BTreeMap<[u32; 2], Members>,
}

/// An availability and its reason, as a stored value states it.
type Status = (Availability, Option<UnavailableReason>);

/// A stored record.
struct StoredRecord {
    /// Its index among the file's records.
    index: usize,
    id: String,
    position: [u32; 2],
    /// `TYPE_MEMBER_COUNT` in E by profile number.
    members: Vec<Status>,
}

/// A stored file.
struct Stored {
    ordinal: usize,
    path: String,
    file: u32,
    /// `RECORD_TYPE_COUNT` in E by profile number.
    counted: Vec<Status>,
    records: Vec<StoredRecord>,
}

/// The record targets the units of each profile observed.
pub(crate) struct TypeLedger {
    profiles: Vec<String>,
    /// By profile, then by file ledger number.
    files: Vec<HashMap<u32, FileTargets>>,
    stored: Vec<Stored>,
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
    Targets(BTreeSet<usize>),
    Unavailable(Availability, UnavailableReason),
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

impl TypeLedger {
    pub(crate) fn new(profiles: Vec<String>) -> Self {
        let count = profiles.len();
        Self {
            profiles,
            files: (0..count).map(|_| HashMap::new()).collect(),
            stored: Vec::new(),
        }
    }

    /// The member targets one unit of profile number `profile` observed.
    /// `files` are its analyzed files as ledger numbers (its own file, then
    /// its headers; `None`: excluded, ADR-023, whose records are not
    /// entities), `nodes` the same with an excluded file's number too.
    pub(crate) fn observe_unit(
        &mut self,
        profile: usize,
        files: &[Option<u32>],
        nodes: &[u32],
        result: &ProfileResult,
    ) -> Result<(), AnalyzeError> {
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
            let seen = self.files[profile].entry(file).or_default();
            let placed = if at == 0 {
                seen.own.insert(BTreeMap::new())
            } else {
                &mut seen.read
            };
            for record in records {
                let members = placed.entry(record.position).or_default();
                for (member, targets) in places(record, nodes)? {
                    members.entry(member).or_default().insert(targets);
                }
            }
        }
        Ok(())
    }

    /// The file numbered `file` is stored as the `ordinal`th.
    pub(crate) fn stored(
        &mut self,
        ordinal: usize,
        file: u32,
        snapshot: &FileSnapshot,
    ) -> Result<(), AnalyzeError> {
        if self.profiles.is_empty() {
            return Ok(());
        }
        let missing = |what: &str| {
            AnalyzeError::Analysis(format!("{}: no {what} in E for a profile", snapshot.path))
        };
        let counted = self
            .profiles
            .iter()
            .map(|profile| {
                status_of(&snapshot.values, "RECORD_TYPE_COUNT", profile)
                    .ok_or_else(|| missing("RECORD_TYPE_COUNT"))
            })
            .collect::<Result<_, _>>()?;
        let records = snapshot
            .records
            .iter()
            .enumerate()
            .map(|(index, record)| {
                let members = self
                    .profiles
                    .iter()
                    .map(|profile| {
                        status_of(&record.values, "TYPE_MEMBER_COUNT", profile)
                            .ok_or_else(|| missing("TYPE_MEMBER_COUNT"))
                    })
                    .collect::<Result<_, _>>()?;
                Ok(StoredRecord {
                    index,
                    id: record.id.clone(),
                    position: record.source_range.start,
                    members,
                })
            })
            .collect::<Result<_, AnalyzeError>>()?;
        self.stored.push(Stored {
            ordinal,
            path: snapshot.path.clone(),
            file,
            counted,
            records,
        });
        Ok(())
    }

    /// Hand the values of every stored file and its records to `emit`, file by
    /// file, each as it is built: what the graphs of all the files decide is
    /// kept as readings, and a value record is made only when its file is
    /// handed over (the values of all the files are never held at once).
    /// `emit` gives `false` to stop; this gives whether every file was handed
    /// over.
    pub(crate) fn into_values(
        self,
        emit: &mut dyn FnMut(FileTypeValues) -> bool,
    ) -> Result<bool, AnalyzeError> {
        // The record entities, numbered in storing order.
        let nodes: Vec<(usize, &StoredRecord)> = self
            .stored
            .iter()
            .enumerate()
            .flat_map(|(file, stored)| stored.records.iter().map(move |record| (file, record)))
            .collect();
        let node_of: HashMap<Place, usize> = nodes
            .iter()
            .enumerate()
            .map(|(node, (file, record))| ((self.stored[*file].file, record.position), node))
            .collect();
        // By profile number, in the order of `nodes` and of the stored files:
        // `TYPE_FAN_OUT` and `TYPE_FAN_IN` of each record, `TYPE_CYCLE_COUNT`
        // of each file.
        let mut record_readings: Vec<std::vec::IntoIter<[Reading; 2]>> = Vec::new();
        let mut file_readings: Vec<std::vec::IntoIter<Reading>> = Vec::new();
        // The number of each stored file's first record node.
        let mut starts = Vec::with_capacity(self.stored.len());
        let mut start = 0;
        for stored in &self.stored {
            starts.push(start);
            start += stored.records.len();
        }
        for number in 0..self.profiles.len() {
            let fan_out = nodes
                .iter()
                .map(|(file, record)| {
                    fan_out(
                        &self.stored[*file],
                        record,
                        number,
                        self.files[number].get(&self.stored[*file].file),
                        &node_of,
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            // ADR-062: an edge may be missing where a record's targets are not
            // known for a reason other than the profile not building it.
            let incomplete = fan_out.iter().any(|edges| {
                matches!(
                    edges,
                    FanOut::Unavailable(Availability::NotAvailable | Availability::Unknown, reason)
                        if *reason != UnavailableReason::MissingBuildProfile
                )
            });
            let targets: Vec<Vec<u32>> = fan_out
                .iter()
                .map(|edges| match edges {
                    FanOut::Targets(targets) => {
                        targets.iter().map(|&target| target as u32).collect()
                    }
                    FanOut::Unavailable(..) => Vec::new(),
                })
                .collect();
            let mut fan_in = vec![0i64; nodes.len()];
            for (node, targets) in targets.iter().enumerate() {
                for &target in targets {
                    if target as usize != node {
                        fan_in[target as usize] += 1;
                    }
                }
            }
            let component = components(&targets);
            let mut sizes = vec![0usize; nodes.len()];
            for &number in &component {
                sizes[number as usize] += 1;
            }
            let graph_unknown = || Reading::unknown(UnavailableReason::IncompleteDependencyGraph);
            let mut records = Vec::with_capacity(nodes.len());
            for (node, (_, record)) in nodes.iter().enumerate() {
                let out_reading = match &fan_out[node] {
                    FanOut::Targets(targets) => Reading::available((targets.len() as i64).into()),
                    FanOut::Unavailable(availability, reason) => {
                        Reading::unavailable(*availability, *reason)
                    }
                };
                let in_reading = if incomplete {
                    graph_unknown()
                } else {
                    match record.members[number] {
                        (Availability::Available, _) => Reading::available(fan_in[node].into()),
                        status => reading_of(status, &record.id)?,
                    }
                };
                records.push([out_reading, in_reading]);
            }
            record_readings.push(records.into_iter());
            let mut files = Vec::with_capacity(self.stored.len());
            for (at, stored) in self.stored.iter().enumerate() {
                let cycles = if incomplete {
                    graph_unknown()
                } else {
                    match stored.counted[number] {
                        (Availability::Available, _) => {
                            let mut cyclic = BTreeSet::new();
                            let mut self_edges = 0i64;
                            for node in starts[at]..starts[at] + stored.records.len() {
                                let part = component[node];
                                if sizes[part as usize] >= 2 {
                                    cyclic.insert(part);
                                } else if targets[node].contains(&(node as u32)) {
                                    self_edges += 1;
                                }
                            }
                            Reading::available((cyclic.len() as i64 + self_edges).into())
                        }
                        status => reading_of(status, &stored.path)?,
                    }
                };
                files.push(cycles);
            }
            file_readings.push(files.into_iter());
        }
        for stored in &self.stored {
            let mut file = Vec::with_capacity(self.profiles.len());
            let mut records: Vec<(usize, Vec<MetricValue>)> = stored
                .records
                .iter()
                .map(|record| (record.index, Vec::new()))
                .collect();
            for (number, profile) in self.profiles.iter().enumerate() {
                file.push(build_metric(
                    "TYPE_CYCLE_COUNT",
                    Scope::I,
                    EntityKind::File,
                    &stored.path,
                    Some(profile),
                    file_readings[number].next().expect("a reading per file"),
                )?);
                for (record, (_, values)) in stored.records.iter().zip(&mut records) {
                    let readings = record_readings[number]
                        .next()
                        .expect("a reading pair per record");
                    for (metric, reading) in
                        ["TYPE_FAN_OUT", "TYPE_FAN_IN"].into_iter().zip(readings)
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
            if !emit(FileTypeValues {
                ordinal: stored.ordinal,
                path: stored.path.clone(),
                file,
                records,
            }) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// The members of `record` with their targets as ledger places.
fn places(
    record: &RecordEffect,
    nodes: &[u32],
) -> Result<BTreeMap<Place, BTreeSet<Place>>, AnalyzeError> {
    let place = |[at, line, column]: [u32; 3]| -> Result<Place, AnalyzeError> {
        let file = nodes.get(at as usize).ok_or_else(|| {
            AnalyzeError::Analysis("a record member names no analyzed file".into())
        })?;
        Ok((*file, [line, column]))
    };
    let mut placed: BTreeMap<Place, BTreeSet<Place>> = BTreeMap::new();
    for target in &record.targets {
        placed
            .entry(place(target.member)?)
            .or_default()
            .insert(place(target.target)?);
    }
    Ok(placed)
}

/// ADR-062 `TYPE_FAN_OUT` of `record` (of the file `stored`) in profile number
/// `profile`: available as its `TYPE_MEMBER_COUNT` in E, decided by the
/// file's own unit or by every unit that read it; the union of its members'
/// targets that are record entities (`node_of`), unknown where units resolve
/// one member to different record entities.
fn fan_out(
    stored: &Stored,
    record: &StoredRecord,
    profile: usize,
    seen: Option<&FileTargets>,
    node_of: &HashMap<Place, usize>,
) -> Result<FanOut, AnalyzeError> {
    let (availability, reason) = record.members[profile];
    if availability != Availability::Available {
        let reason = reason.ok_or_else(|| {
            AnalyzeError::Analysis(format!(
                "{}: an unavailable value without a reason",
                record.id
            ))
        })?;
        return Ok(FanOut::Unavailable(availability, reason));
    }
    let unseen = || {
        AnalyzeError::Analysis(format!(
            "{}: {} has E without a unit that read it",
            stored.path, record.id
        ))
    };
    let seen = seen.ok_or_else(unseen)?;
    let members = match &seen.own {
        Some(own) => own.get(&record.position),
        None => seen.read.get(&record.position),
    }
    .ok_or_else(unseen)?;
    let mut union = BTreeSet::new();
    for seen in members.values() {
        // What each unit resolved the member to; a unit that sees a
        // definition that is no record entity resolves it to none.
        let resolved: Vec<BTreeSet<usize>> = seen
            .iter()
            .map(|targets| {
                targets
                    .iter()
                    .filter_map(|place| node_of.get(place).copied())
                    .collect()
            })
            .filter(|resolved: &BTreeSet<usize>| !resolved.is_empty())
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
