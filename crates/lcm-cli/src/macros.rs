//! ADR-026: the per-profile values of the macro definitions. A definition's
//! references come from every translation unit that read its file, also units
//! analyzed after the file was stored, so the values are written once every
//! unit has been analyzed. Only the reference positions and counts, and per
//! source call position one (produced, written, depth, side effect) (ADR-029,
//! ADR-032), are kept per definition, never output records (ADR-015). The
//! file's `M_UNUSED_COUNT` (ADR-032) depends on those references, so it is
//! written with them.
//!
//! ADR-035: the include edges of the analyzed files come from the same units
//! and are unavailable as their macro values are, so the ledger keeps them
//! too; the include values of a file depend on the whole profile's graph and
//! are written with them.
//!
//! ADR-060: `HEADER_COUPLING` counts the units that read a file other than as
//! their main file, and `MACRO_COUPLING` the other files holding the
//! definitions referenced from the file's positions; both are known once
//! every unit has been analyzed, so they are written with the values above.
//!
//! ADR-072: the units' observations are kept in the analysis's work tables
//! (`lcm_storage::Scratch`), not in memory. This ledger decides what the
//! metrics are: it loads one file's uses of one profile at a time, once every
//! unit has been analyzed, and reads them with the rules below.

use std::collections::{BTreeSet, HashMap};

use lcm_core::{
    Availability, EntityKind, IncludeRecord, IncludeTargetKind, MetricValue, Scope,
    UnavailableReason,
};
use lcm_cpp_bridge::{EffectiveUnavailableReason, Include, IncludeTarget, MacroPoints, MacroUses};
use lcm_storage::{
    Dependence, IncludeEdge, MacroCall, MacroDefinition, MacroFile, MacroPart, MacroPointsAt,
    MacroReference, MacroView, Scratch,
};
use sha2::{Digest, Sha256};

use crate::analyze::{AnalyzeError, RECEIVED, build_metric, function_count_e, unavailable};
use crate::includes::{Graph, Node};
use crate::source_metrics::Reading;
use crate::unseen::UnseenReads;

/// One file's definitions in one profile, as the units used them.
struct ProfileUse {
    /// The units of the profile that read the file and have an E.
    units: u32,
    /// ADR-093: a unit of the profile may have read the file unnoticed: what
    /// its definitions are used by is then not known.
    unseen: bool,
    /// A unit of the profile read the file.
    read: bool,
    /// The first unit, in input order, that read the file and whose error
    /// withheld its E.
    unavailable: Option<EffectiveUnavailableReason>,
    /// The error of the file's own unit, the one whose main file it is.
    own_unavailable: Option<EffectiveUnavailableReason>,
    /// By definition index; one no unit used has the default.
    definitions: Vec<MacroDefinition>,
    /// ADR-035: the include edges written in the file, as (position of the
    /// `#`, target), from every unit with an E.
    includes: Vec<([u32; 2], Node)>,
    /// ADR-060: the units that read the file other than as their main file.
    readers: u32,
    /// ADR-060: the other files whose definitions the units with an E
    /// referenced from the file's positions.
    coupled: Coupled,
}

/// ADR-060: how many files hold the definitions referenced from one file's
/// positions, as the units with an E saw them: its own unit (ADR-024: a unit
/// decides its own file), or the units that read it as a header.
struct Coupled {
    own: Option<u32>,
    /// What the first reading unit saw.
    read: Option<u32>,
    /// A later reading unit saw a different set.
    read_dependent: bool,
}

impl ProfileUse {
    fn new(file: MacroFile, unseen: bool) -> Result<Self, AnalyzeError> {
        Ok(Self {
            units: file.units,
            unseen,
            read: file.read,
            unavailable: file.unavailable.map(reason_from_code).transpose()?,
            own_unavailable: file.own_unavailable.map(reason_from_code).transpose()?,
            definitions: file.definitions,
            includes: file
                .includes
                .iter()
                .map(|edge| ([edge.line, edge.column], node(edge)))
                .collect(),
            readers: file.readers,
            coupled: Coupled {
                own: file.own_coupling,
                read: file.read_coupling,
                read_dependent: file.read_dependent,
            },
        })
    }

    /// ADR-115: a value that needs every unit of the profile, while one that
    /// it needs is not complete: the reason of the file's own unit if that
    /// failed, else that another unit is not complete.
    fn undecided(&self) -> Reading {
        let (availability, reason) = match self.own_unavailable {
            Some(reason) => unavailable(reason),
            None => (
                Availability::Unknown,
                UnavailableReason::IncompleteTranslationUnit,
            ),
        };
        Reading::unavailable(availability, reason)
    }
}

/// The node an include edge points to.
fn node(edge: &IncludeEdge) -> Node {
    if edge.external {
        Node::External(edge.target)
    } else {
        Node::File(edge.target)
    }
}

/// The reason code the work tables keep of a withheld E.
pub(crate) fn reason_code(reason: EffectiveUnavailableReason) -> u8 {
    match reason {
        EffectiveUnavailableReason::NotApplicable => 0,
        EffectiveUnavailableReason::UnmatchedFunction => 1,
        EffectiveUnavailableReason::UnresolvedEffectiveStructure => 2,
        EffectiveUnavailableReason::MissingHeader => 3,
        EffectiveUnavailableReason::UnsupportedCompilerFlag => 4,
        EffectiveUnavailableReason::FrontendError => 5,
        EffectiveUnavailableReason::InclusionDependent => 6,
        EffectiveUnavailableReason::InternalError => 7,
    }
}

pub(crate) fn reason_from_code(code: u8) -> Result<EffectiveUnavailableReason, AnalyzeError> {
    Ok(match code {
        0 => EffectiveUnavailableReason::NotApplicable,
        1 => EffectiveUnavailableReason::UnmatchedFunction,
        2 => EffectiveUnavailableReason::UnresolvedEffectiveStructure,
        3 => EffectiveUnavailableReason::MissingHeader,
        4 => EffectiveUnavailableReason::UnsupportedCompilerFlag,
        5 => EffectiveUnavailableReason::FrontendError,
        6 => EffectiveUnavailableReason::InclusionDependent,
        7 => EffectiveUnavailableReason::InternalError,
        _ => {
            return Err(AnalyzeError::Analysis(format!(
                "the work tables keep the unknown reason code {code}"
            )));
        }
    })
}

/// The profile number as the work tables key it.
fn number(profile: usize) -> u32 {
    u32::try_from(profile).expect("fewer than 2^32 profiles")
}

/// The decisions about the analyzed files' definitions; what the units
/// observed is in the work tables.
pub(crate) struct MacroLedger {
    profiles: Vec<String>,
}

/// The per-profile values of one stored file's definitions, and the file's
/// own values that depend on them, with its include edges.
pub(crate) struct FileMacroValues {
    pub(crate) ordinal: usize,
    pub(crate) path: String,
    /// The file's `M_UNUSED_COUNT` in profile order, then its include values
    /// (ADR-035) profile by profile.
    pub(crate) file: Vec<MetricValue>,
    /// (definition index, its values in profile order).
    pub(crate) definitions: Vec<(usize, Vec<MetricValue>)>,
    /// ADR-035: the include edges written in the file.
    pub(crate) includes: Vec<IncludeRecord>,
}

impl MacroLedger {
    pub(crate) fn new(profiles: Vec<String>) -> Self {
        Self { profiles }
    }

    /// A unit of profile number `profile` that could not be analyzed at all
    /// (ADR-091) fails the values that need every unit, as a unit whose E was
    /// withheld for `frontend_error` does.
    pub(crate) fn lost_unit(&self, scratch: &Scratch, profile: usize) -> Result<(), AnalyzeError> {
        scratch.macro_failed(number(profile))?;
        Ok(())
    }

    /// What one unit of profile number `profile` did with the definitions of
    /// the files it read: `files` are its analyzed files as numbers (`None`:
    /// excluded, ADR-023), `uses` their definitions (all `None` when an error
    /// withheld the unit's E, for `withheld`). Units come in input order.
    pub(crate) fn observe_unit(
        &mut self,
        scratch: &Scratch,
        profile: usize,
        files: &[Option<u32>],
        uses: &[Option<&MacroUses>],
        withheld: Option<EffectiveUnavailableReason>,
    ) -> Result<(), AnalyzeError> {
        let profile_number = number(profile);
        let own = files.first().copied().flatten();
        for (at, (file, uses)) in files.iter().zip(uses).enumerate() {
            let Some(file) = *file else { continue };
            scratch.macro_read(profile_number, file, at != 0 && Some(file) != own)?;
            let Some(uses) = uses else {
                let reason = withheld.expect(RECEIVED);
                let is_own = Some(file) == own;
                scratch.macro_withheld(profile_number, file, reason_code(reason), is_own)?;
                continue;
            };
            let view = view(files, uses);
            let hash = view_hash(&view);
            scratch.macro_unit(profile_number, file, &uses.skipped, &hash, || view)?;
        }
        if withheld.is_none() {
            self.observe_coupling(scratch, profile_number, files, uses)?;
        }
        Ok(())
    }

    /// ADR-060: the other files whose definitions one unit with an E
    /// referenced from each of its analyzed files' positions (`#if`
    /// expressions and replacement lists included, ADR-026).
    fn observe_coupling(
        &mut self,
        scratch: &Scratch,
        profile: u32,
        files: &[Option<u32>],
        uses: &[Option<&MacroUses>],
    ) -> Result<(), AnalyzeError> {
        let mut coupled: HashMap<u32, BTreeSet<u32>> = HashMap::new();
        for (file, uses) in files.iter().zip(uses) {
            let (Some(file), Some(uses)) = (*file, uses) else {
                continue;
            };
            for &[_, at, _] in &uses.references {
                // A reference written in an excluded file is not counted.
                let Some(Some(at)) = files.get(at as usize).copied() else {
                    continue;
                };
                if at != file {
                    coupled.entry(at).or_default().insert(file);
                }
            }
        }
        let own = files.first().copied().flatten();
        for (at, file) in files.iter().enumerate() {
            let Some(file) = *file else { continue };
            // The main file read again as a header is decided by its unit.
            if at != 0 && Some(file) == own {
                continue;
            }
            let set = coupled.get(&file).cloned().unwrap_or_default();
            if at == 0 {
                scratch.macro_own_coupling(profile, file, set.len())?;
            } else {
                let set: Vec<u32> = set.into_iter().collect();
                scratch.macro_read_coupling(profile, file, &set)?;
            }
        }
        Ok(())
    }

    /// ADR-035: the include directives one unit of profile number `profile`
    /// processed. `files` are its analyzed files as in
    /// [`observe_unit`](Self::observe_unit), `nodes` the same files' numbers
    /// also for the excluded ones (an edge may point to one), and `includes`
    /// their directives (all `None` when an error withheld the unit's E, for
    /// `withheld`). Units come in input order.
    pub(crate) fn observe_includes(
        &mut self,
        scratch: &Scratch,
        profile: usize,
        files: &[Option<u32>],
        nodes: &[u32],
        includes: &[Option<&[Include]>],
        withheld: Option<EffectiveUnavailableReason>,
    ) -> Result<(), AnalyzeError> {
        let profile_number = number(profile);
        if withheld.is_some() {
            scratch.macro_failed(profile_number)?;
        }
        for (file, includes) in files.iter().zip(includes) {
            // The directives of an excluded file are not recorded.
            let Some(file) = *file else { continue };
            let Some(includes) = includes else { continue };
            let mut edges = Vec::with_capacity(includes.len());
            for include in *includes {
                let (external, target) = match &include.target {
                    IncludeTarget::File(index) => (false, nodes[*index as usize]),
                    IncludeTarget::External(name) => (true, scratch.macro_external(name)?),
                };
                edges.push(IncludeEdge {
                    line: include.position[0],
                    column: include.position[1],
                    external,
                    target,
                });
            }
            let mut hash = Sha256::new();
            for edge in &edges {
                hash.update(edge.line.to_le_bytes());
                hash.update(edge.column.to_le_bytes());
                hash.update([u8::from(edge.external)]);
                hash.update(edge.target.to_le_bytes());
            }
            scratch.macro_includes(profile_number, file, &hash.finalize().into(), || edges)?;
        }
        Ok(())
    }

    /// The points of one function, as the unit (or units) that decide its E
    /// in profile number `profile` give them (`file` already a file number).
    pub(crate) fn add_points(
        &mut self,
        scratch: &Scratch,
        profile: usize,
        points: &[MacroPoints],
    ) -> Result<(), AnalyzeError> {
        for point in points {
            scratch.macro_points(
                number(profile),
                point.file,
                point.definition,
                &MacroPointsAt {
                    resolved: point.resolved,
                    unresolved: point.unresolved,
                    statements: point.statements,
                    expressions: point.expressions,
                    continuations: point.continuations,
                },
            )?;
        }
        Ok(())
    }

    /// The units that compile one function, or the times one unit reads it
    /// (ADR-083), attribute different `part`s to the definition (ADR-026
    /// supplement, ADR-030).
    pub(crate) fn dependent(
        &mut self,
        scratch: &Scratch,
        profile: usize,
        file: u32,
        definition: u32,
        part: MacroPart,
        reason: Dependence,
    ) -> Result<(), AnalyzeError> {
        scratch.macro_dependent(number(profile), file, definition, part, reason)?;
        Ok(())
    }

    /// The file numbered `file` (stored, as `path`) has definitions `ids` and
    /// file values `values`.
    pub(crate) fn stored(
        &mut self,
        scratch: &Scratch,
        file: u32,
        path: &str,
        ids: &[String],
        values: &[MetricValue],
    ) -> Result<(), AnalyzeError> {
        if self.profiles.is_empty() {
            return Ok(());
        }
        // ADR-060: `FUNCTION_COUNT` in E by profile number, whose availability
        // `MACRO_COUPLING` has.
        let counted: Vec<(Availability, Option<UnavailableReason>)> = self
            .profiles
            .iter()
            .map(|profile| {
                function_count_e(values, profile).ok_or_else(|| {
                    AnalyzeError::Analysis(format!("{path}: no FUNCTION_COUNT in E for {profile}"))
                })
            })
            .collect::<Result<_, _>>()?;
        let counted =
            serde_json::to_vec(&counted).map_err(|err| AnalyzeError::Analysis(err.to_string()))?;
        scratch.macro_store(file, &counted, ids)?;
        Ok(())
    }

    /// Hand the values of every stored file's definitions, and its include
    /// values and edges, file by file to `store`, which says whether to go
    /// on; whether it did.
    pub(crate) fn into_values(
        self,
        scratch: &Scratch,
        unseen: &UnseenReads,
        store: &mut dyn FnMut(FileMacroValues) -> bool,
    ) -> Result<bool, AnalyzeError> {
        let profiles = &self.profiles;
        let files = scratch.file_count()?;
        let externals = scratch.macro_external_names()?;
        let failed = scratch.macro_failures(profiles.len())?;
        let graphs: Vec<Graph> = (0..profiles.len())
            .map(|profile| {
                let targets = scratch.macro_include_targets(number(profile), files)?;
                Ok(Graph::new(
                    targets
                        .into_iter()
                        .map(|targets| {
                            targets
                                .into_iter()
                                .map(|(external, target)| {
                                    node(&IncludeEdge {
                                        line: 0,
                                        column: 0,
                                        external,
                                        target,
                                    })
                                })
                                .collect()
                        })
                        .collect(),
                ))
            })
            .collect::<Result<_, AnalyzeError>>()?;
        for number_of_file in scratch.macro_stored_files()? {
            let (ordinal, path) = scratch.stored_file(number_of_file)?;
            let (counted, ids) = scratch.macro_stored(number_of_file)?;
            let counted: Vec<(Availability, Option<UnavailableReason>)> =
                serde_json::from_slice(&counted)
                    .map_err(|err| AnalyzeError::Analysis(err.to_string()))?;
            let uses: Vec<ProfileUse> = (0..profiles.len())
                .map(|profile| {
                    let read = scratch.macro_file(number(profile), number_of_file)?;
                    ProfileUse::new(read, unseen.hides(profile, number_of_file))
                })
                .collect::<Result<_, AnalyzeError>>()?;
            let mut values = profiles
                .iter()
                .zip(&uses)
                .map(|(profile, read)| {
                    build_metric(
                        "M_UNUSED_COUNT",
                        Scope::M,
                        EntityKind::File,
                        &path,
                        Some(profile),
                        unused(read, ids.len()),
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            let mut includes = Vec::new();
            for (index, (profile, read)) in profiles.iter().zip(&uses).enumerate() {
                let readings =
                    include_readings(read, failed[index], &graphs[index], number_of_file);
                let coupling = [
                    header_coupling(read, failed[index]),
                    macro_coupling(&path, read, counted[index])?,
                ];
                for (metric, reading) in INCLUDE_METRICS
                    .into_iter()
                    .zip(readings)
                    .chain(COUPLING_METRICS.into_iter().zip(coupling))
                {
                    values.push(build_metric(
                        metric,
                        Scope::I,
                        EntityKind::File,
                        &path,
                        Some(profile),
                        reading,
                    )?);
                }
                includes.extend(
                    read.includes
                        .iter()
                        .map(|&(position, target)| {
                            let (target, target_kind) = match target {
                                Node::File(file) => (scratch.path(file)?, IncludeTargetKind::File),
                                Node::External(name) => (
                                    externals[name as usize].clone(),
                                    IncludeTargetKind::External,
                                ),
                            };
                            Ok::<_, AnalyzeError>(IncludeRecord {
                                build_profile_id: profile.clone(),
                                position,
                                target,
                                target_kind,
                            })
                        })
                        .collect::<Result<Vec<_>, _>>()?,
                );
            }
            let definitions = definition_values(profiles, &uses, &ids)?;
            let more = store(FileMacroValues {
                ordinal,
                path,
                file: values,
                definitions,
                includes,
            });
            if !more {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// What one unit gave for one file, with the positions as file numbers
/// (references and calls written in an excluded file are not counted).
fn view(files: &[Option<u32>], uses: &MacroUses) -> MacroView {
    let mut calls = Vec::with_capacity(uses.expansions.len());
    for &(definition, at, offset, produced, written, depth, side_effect) in &uses.expansions {
        // A call written in an excluded file is not counted.
        let Some(at) = files[at as usize] else {
            continue;
        };
        calls.push(MacroCall {
            definition,
            at_file: at,
            at_offset: offset,
            produced,
            written,
            depth,
            side_effect,
        });
    }
    let mut references = Vec::with_capacity(uses.references.len());
    for (list, unresolved) in [
        (&uses.references, false),
        (&uses.unresolved_expansions, true),
    ] {
        for &[definition, at, offset] in list {
            // A reference written in an excluded file is not counted.
            let Some(at) = files[at as usize] else {
                continue;
            };
            references.push(MacroReference {
                definition,
                at_file: at,
                at_offset: offset,
                unresolved,
            });
        }
    }
    MacroView {
        tested: uses.tested.clone(),
        calls,
        references,
    }
}

/// The SHA-256 that tells two views apart.
fn view_hash(view: &MacroView) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update((view.tested.len() as u64).to_le_bytes());
    for definition in &view.tested {
        hash.update(definition.to_le_bytes());
    }
    hash.update((view.calls.len() as u64).to_le_bytes());
    for call in &view.calls {
        hash.update(call.definition.to_le_bytes());
        hash.update(call.at_file.to_le_bytes());
        hash.update(call.at_offset.to_le_bytes());
        hash.update(call.produced.to_le_bytes());
        hash.update(call.written.to_le_bytes());
        hash.update(call.depth.to_le_bytes());
        hash.update([u8::from(call.side_effect)]);
    }
    for reference in &view.references {
        hash.update(reference.definition.to_le_bytes());
        hash.update(reference.at_file.to_le_bytes());
        hash.update(reference.at_offset.to_le_bytes());
        hash.update([u8::from(reference.unresolved)]);
    }
    hash.finalize().into()
}

/// ADR-035: a file's include metrics, in the order of [`include_readings`].
const INCLUDE_METRICS: [&str; 5] = [
    "INCLUDE_COUNT",
    "INCLUDE_FAN_OUT",
    "RECURSIVE_INCLUDE_COUNT",
    "INCLUDE_FAN_IN",
    "CIRCULAR_INCLUDE_COUNT",
];

/// ADR-035: the include values of the file numbered `file` in one profile.
/// Unavailable as `PP_ACTIVE_BRANCH_COUNT` is; the values that use the graph
/// also when any unit of the profile (`failed`) withheld its E, and with the
/// reason of ADR-115.
fn include_readings(read: &ProfileUse, failed: bool, graph: &Graph, file: u32) -> [Reading; 5] {
    let all = |availability, reason| [(); 5].map(|()| Reading::unavailable(availability, reason));
    if !read.read {
        return all(
            Availability::NotAvailable,
            UnavailableReason::MissingBuildProfile,
        );
    }
    if let Some(reason) = read.unavailable {
        let (availability, reason) = unavailable(reason);
        let read_by = Reading::unavailable(availability, reason);
        let graph = read.undecided();
        return [
            read_by.clone(),
            read_by,
            graph.clone(),
            graph.clone(),
            graph,
        ];
    }
    let count = |count: usize| Reading::available((count as i64).into());
    let positions: BTreeSet<_> = read
        .includes
        .iter()
        .map(|&(position, _)| position)
        .collect();
    let [recursive, fan_in, circular] = if failed {
        [(); 3].map(|()| read.undecided())
    } else {
        [
            count(graph.reachable(file)),
            count(graph.fan_in(file) as usize),
            count(usize::from(graph.circular(file))),
        ]
    };
    [
        count(positions.len()),
        count(graph.fan_out(file)),
        recursive,
        fan_in,
        circular,
    ]
}

/// ADR-060: a file's coupling metrics, in the order of [`header_coupling`]
/// and [`macro_coupling`].
const COUPLING_METRICS: [&str; 2] = ["HEADER_COUPLING", "MACRO_COUPLING"];

/// ADR-060 `HEADER_COUPLING` of a file in one profile: the units that read it
/// other than as their main file. Unavailable as `INCLUDE_FAN_IN` is (ADR-060
/// supplement): `missing_build_profile` when no unit read the file; otherwise
/// a failed unit that read it, or any failed unit of the profile (`failed`,
/// which may have stopped before reading it), withholds it (ADR-115).
fn header_coupling(read: &ProfileUse, failed: bool) -> Reading {
    if !read.read {
        return Reading::unavailable(
            Availability::NotAvailable,
            UnavailableReason::MissingBuildProfile,
        );
    }
    if read.unavailable.is_some() || failed {
        return read.undecided();
    }
    Reading::available(i64::from(read.readers).into())
}

/// ADR-060 `MACRO_COUPLING` of the file `path` in one profile: the other
/// files holding the definitions referenced from its positions, as the units
/// that decide its E saw them (its own unit, or every unit that read it).
/// Available as `FUNCTION_COUNT` in E is (`counted`); a header whose units saw
/// different sets is `translation_unit_dependent`.
fn macro_coupling(
    path: &str,
    read: &ProfileUse,
    counted: (Availability, Option<UnavailableReason>),
) -> Result<Reading, AnalyzeError> {
    if counted.0 != Availability::Available {
        let reason = counted.1.ok_or_else(|| {
            AnalyzeError::Analysis(format!(
                "{path}: an unavailable FUNCTION_COUNT without a reason"
            ))
        })?;
        return Ok(Reading::unavailable(counted.0, reason));
    }
    let coupled = &read.coupled;
    let held = match (coupled.own, coupled.read) {
        (Some(own), _) => own,
        (None, Some(_)) if coupled.read_dependent => {
            return Ok(Reading::unknown(
                UnavailableReason::TranslationUnitDependent,
            ));
        }
        (None, Some(read)) => read,
        (None, None) => {
            return Err(AnalyzeError::Analysis(format!(
                "{path}: FUNCTION_COUNT is known without a unit"
            )));
        }
    };
    Ok(Reading::available(i64::from(held).into()))
}

/// ADR-032 `M_UNUSED_COUNT` of a file with `definitions` definitions in one
/// profile: those the profile does not skip that no unit referenced or tested.
/// Unavailable as their `M_REFERENCE_COUNT` is.
fn unused(read: &ProfileUse, definitions: usize) -> Reading {
    if read.unavailable.is_some() || read.unseen {
        return read.undecided();
    }
    if !read.read {
        return Reading::unavailable(
            Availability::NotAvailable,
            UnavailableReason::MissingBuildProfile,
        );
    }
    let unused = (0..definitions)
        .filter(|&index| {
            read.definitions.get(index).is_none_or(|used| {
                used.skipped != read.units && used.references == 0 && !used.tested
            })
        })
        .count();
    Reading::available((unused as i64).into())
}

fn definition_values(
    profiles: &[String],
    uses: &[ProfileUse],
    ids: &[String],
) -> Result<Vec<(usize, Vec<MetricValue>)>, AnalyzeError> {
    let unused = MacroDefinition::default();
    ids.iter()
        .enumerate()
        .map(|(index, id)| {
            let mut values = Vec::with_capacity(profiles.len() * METRICS.len());
            for (profile, read) in profiles.iter().zip(uses) {
                let used = read.definitions.get(index).unwrap_or(&unused);
                let readings = readings(read, used);
                for (metric, reading) in METRICS.into_iter().zip(readings) {
                    values.push(build_metric(
                        metric,
                        Scope::M,
                        EntityKind::Macro,
                        id,
                        Some(profile),
                        reading,
                    )?);
                }
            }
            Ok((index, values))
        })
        .collect()
}

/// The per-profile metrics of a definition, in the order of [`readings`].
const METRICS: [&str; 11] = [
    "M_REFERENCE_COUNT",
    "M_UNRESOLVED_EXPANSION_COUNT",
    "MACRO_TRACE_COVERAGE",
    "M_EXPANSION_TOKENS",
    "M_SOURCE_EXPANSION_RATIO",
    "M_EXPANSION_DEPTH",
    "M_CONTROL_CONTRIBUTION",
    "M_STATEMENT_CONTRIBUTION",
    "M_EXPRESSION_CONTRIBUTION",
    "M_SIDE_EFFECT_COUNT",
    "M_CONTINUATION_CONTRIBUTION",
];

/// ADR-026/029/030/032: no unit read the file, a unit that read it failed (the
/// first one's reason), every unit skipped the definition, or the counts.
fn readings(read: &ProfileUse, used: &MacroDefinition) -> [Reading; 11] {
    let all = |availability, reason| [(); 11].map(|()| Reading::unavailable(availability, reason));
    if read.unavailable.is_some() || read.unseen {
        return [(); 11].map(|()| read.undecided());
    }
    if !read.read {
        return all(
            Availability::NotAvailable,
            UnavailableReason::MissingBuildProfile,
        );
    }
    // Every unit that read the file skipped the definition's arm.
    if used.skipped == read.units {
        return all(
            Availability::NotApplicable,
            UnavailableReason::NotApplicable,
        );
    }
    let count = |count: i64| Reading::available(count.into());
    let dependent = |dependence: Dependence| {
        Reading::unknown(match dependence {
            Dependence::TranslationUnit => UnavailableReason::TranslationUnitDependent,
            Dependence::Inclusion => UnavailableReason::InclusionDependent,
        })
    };
    let denominator = used.resolved_points + used.unresolved_points;
    let (coverage, control) = if let Some(dependence) = used.dependent {
        (dependent(dependence), dependent(dependence))
    } else {
        (
            ratio(used.resolved_points, denominator),
            Reading::available(used.resolved_points.into()),
        )
    };
    let [tokens, expansion_ratio, depth, side_effects] = if used.calls_dependent {
        [(); 4].map(|()| dependent(Dependence::TranslationUnit))
    } else {
        [
            Reading::available(used.produced.into()),
            ratio(used.produced, used.written),
            Reading::available(i64::from(used.deepest).into()),
            Reading::available(used.side_effects.into()),
        ]
    };
    let contribution = |dependence: Option<Dependence>, count: i64| {
        dependence.map_or_else(|| Reading::available(count.into()), dependent)
    };
    [
        count(used.references),
        count(used.unresolved_expansions),
        coverage,
        tokens,
        expansion_ratio,
        depth,
        control,
        contribution(used.statements_dependent, used.statements),
        contribution(used.expressions_dependent, used.expressions),
        side_effects,
        contribution(used.continuations_dependent, used.continuations),
    ]
}

/// A ratio kept with its counts; null when the denominator is 0 (ADR-002).
fn ratio(numerator: i64, denominator: i64) -> Reading {
    if denominator == 0 {
        return Reading::empty();
    }
    Reading {
        numerator: Some(numerator),
        denominator: Some(denominator),
        ..Reading::available(
            serde_json::Number::from_f64(numerator as f64 / denominator as f64)
                .expect("a ratio of counts is finite"),
        )
    }
}

/// The points of one function as the units that compile it, or the times one
/// unit reads it (ADR-083), give them (each distinct list once): those all agree
/// on (a part they disagree on is 0), and the definitions and parts they
/// attribute differently (ADR-026 supplement, ADR-030).
pub(crate) fn agreed_points(
    distinct: &[Vec<MacroPoints>],
) -> (Vec<MacroPoints>, Vec<(u32, u32, MacroPart)>) {
    let mut keys: Vec<(u32, u32)> = distinct
        .iter()
        .flatten()
        .map(|point| (point.file, point.definition))
        .collect();
    keys.sort_unstable();
    keys.dedup();
    let mut agreed = Vec::new();
    let mut dependent = Vec::new();
    for key in keys {
        let of = |points: &Vec<MacroPoints>| {
            points
                .iter()
                .find(|point| (point.file, point.definition) == key)
                .map_or((0, 0, 0, 0, 0), |point| {
                    (
                        point.resolved,
                        point.unresolved,
                        point.statements,
                        point.expressions,
                        point.continuations,
                    )
                })
        };
        let given: Vec<_> = distinct.iter().map(of).collect();
        let first = given[0];
        let mut point = MacroPoints {
            file: key.0,
            definition: key.1,
            resolved: first.0,
            unresolved: first.1,
            statements: first.2,
            expressions: first.3,
            continuations: first.4,
        };
        if given.iter().any(|p| (p.0, p.1) != (first.0, first.1)) {
            (point.resolved, point.unresolved) = (0, 0);
            dependent.push((key.0, key.1, MacroPart::Points));
        }
        if given.iter().any(|p| p.2 != first.2) {
            point.statements = 0;
            dependent.push((key.0, key.1, MacroPart::Statements));
        }
        if given.iter().any(|p| p.3 != first.3) {
            point.expressions = 0;
            dependent.push((key.0, key.1, MacroPart::Expressions));
        }
        if given.iter().any(|p| p.4 != first.4) {
            point.continuations = 0;
            dependent.push((key.0, key.1, MacroPart::Continuations));
        }
        agreed.push(point);
    }
    (agreed, dependent)
}
