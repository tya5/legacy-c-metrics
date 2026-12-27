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

use std::collections::{BTreeMap, BTreeSet, HashMap};

use lcm_core::{
    Availability, EntityKind, IncludeRecord, IncludeTargetKind, MetricValue, Scope,
    UnavailableReason,
};
use lcm_cpp_bridge::{EffectiveUnavailableReason, Include, IncludeTarget, MacroPoints, MacroUses};

use crate::analyze::{AnalyzeError, build_metric, function_count_e, unavailable};
use crate::includes::{Graph, Node};
use crate::source_metrics::Reading;

/// Where a macro name token is written: (file, byte offset).
type Position = (u32, u32);

/// One definition in one profile.
#[derive(Default)]
struct DefinitionUse {
    /// The units with an E that had it in an arm they skipped.
    skipped: u32,
    references: BTreeSet<Position>,
    unresolved_expansions: BTreeSet<Position>,
    resolved_points: i64,
    unresolved_points: i64,
    /// The units that compile one function attribute different points to it.
    dependent: bool,
    /// ADR-030: the statements and operator expressions spelled in its
    /// replacement list, and whether the units that compile one function
    /// attribute different numbers of them.
    statements: i64,
    expressions: i64,
    statements_dependent: bool,
    expressions_dependent: bool,
    /// ADR-043: the return, break, continue and goto statements whose keyword
    /// is spelled in its replacement list, and whether the units disagree.
    continuations: i64,
    continuations_dependent: bool,
    /// ADR-029: per source call position, the final tokens produced, the
    /// tokens written and the nesting depth.
    calls: BTreeMap<Position, Call>,
    /// Two expansions at one source call position differ (ADR-029).
    calls_dependent: bool,
    /// ADR-032: a unit tested its name and Clang found it, or it defines the
    /// file's include guard.
    tested: bool,
}

/// One source call position's expansion (ADR-029, ADR-032).
#[derive(Clone, Copy, PartialEq, Eq)]
struct Call {
    produced: u64,
    written: u32,
    depth: u32,
    side_effect: bool,
}

/// One file's definitions in one profile.
#[derive(Default)]
struct ProfileUse {
    /// The units of the profile that read the file and have an E.
    units: u32,
    /// A unit of the profile read the file.
    read: bool,
    /// The first unit, in input order, that read the file and whose error
    /// withheld its E.
    unavailable: Option<EffectiveUnavailableReason>,
    definitions: Vec<DefinitionUse>,
    /// ADR-035: the include edges written in the file, as (position of the
    /// `#`, target), from every unit with an E.
    includes: BTreeSet<([u32; 2], Node)>,
    /// ADR-060: the units that read the file other than as their main file.
    readers: u32,
    /// ADR-060: the other files whose definitions the units with an E
    /// referenced from the file's positions.
    coupled: Coupled,
}

/// ADR-060: the files holding the definitions referenced from one file's
/// positions, as the units with an E saw them: its own unit (ADR-024: a unit
/// decides its own file), or the units that read it as a header.
#[derive(Default)]
struct Coupled {
    own: Option<BTreeSet<u32>>,
    /// The set the first reading unit saw.
    read: Option<BTreeSet<u32>>,
    /// A later reading unit saw a different set.
    read_dependent: bool,
}

impl ProfileUse {
    fn definition(&mut self, index: u32) -> &mut DefinitionUse {
        let index = index as usize;
        if self.definitions.len() <= index {
            self.definitions
                .resize_with(index + 1, DefinitionUse::default);
        }
        &mut self.definitions[index]
    }
}

/// A file whose definitions the units used, that a unit read, or that was
/// stored.
struct FileUse {
    /// Its root-relative path.
    path: String,
    stored: Option<Stored>,
    profiles: Vec<ProfileUse>,
}

/// A stored file.
struct Stored {
    ordinal: usize,
    path: String,
    /// Its definitions' IDs.
    ids: Vec<String>,
    /// ADR-060: `FUNCTION_COUNT` in E by profile number, whose availability
    /// `MACRO_COUPLING` has.
    counted: Vec<(Availability, Option<UnavailableReason>)>,
}

/// The analyzed files' definitions, as the units of each profile used them.
pub(crate) struct MacroLedger {
    profiles: Vec<String>,
    ids: HashMap<String, u32>,
    files: Vec<FileUse>,
    /// ADR-035: the names written for the files outside the root, by number.
    externals: Vec<String>,
    external_ids: HashMap<String, u32>,
    /// Per profile, the first unit in input order whose error withheld its E:
    /// the profile's graph lacks its edges.
    failed: Vec<Option<EffectiveUnavailableReason>>,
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
        let failed = vec![None; profiles.len()];
        Self {
            profiles,
            ids: HashMap::new(),
            files: Vec::new(),
            externals: Vec::new(),
            external_ids: HashMap::new(),
            failed,
        }
    }

    /// The number standing for the root-relative `path` in positions and points.
    /// The root-relative path of every numbered file, by number.
    pub(crate) fn paths(&self) -> Vec<String> {
        self.files.iter().map(|file| file.path.clone()).collect()
    }

    pub(crate) fn file(&mut self, path: &str) -> u32 {
        if let Some(id) = self.ids.get(path) {
            return *id;
        }
        let id = u32::try_from(self.files.len()).expect("fewer than 2^32 files");
        self.ids.insert(path.to_owned(), id);
        let profiles = self.profiles.len();
        self.files.push(FileUse {
            path: path.to_owned(),
            stored: None,
            profiles: (0..profiles).map(|_| ProfileUse::default()).collect(),
        });
        id
    }

    /// What one unit of profile number `profile` did with the definitions of
    /// the files it read: `files` are its analyzed files as numbers (`None`:
    /// excluded, ADR-023), `uses` their definitions (all `None` when an error
    /// withheld the unit's E, for `withheld`). Units come in input order.
    pub(crate) fn observe_unit(
        &mut self,
        profile: usize,
        files: &[Option<u32>],
        uses: &[Option<&MacroUses>],
        withheld: Option<EffectiveUnavailableReason>,
    ) -> Result<(), AnalyzeError> {
        let own = files.first().copied().flatten();
        for (at, (file, uses)) in files.iter().zip(uses).enumerate() {
            let Some(file) = *file else { continue };
            let read = &mut self.files[file as usize].profiles[profile];
            read.read = true;
            if at != 0 && Some(file) != own {
                read.readers += 1;
            }
            let Some(uses) = uses else {
                let reason = withheld.ok_or_else(|| {
                    AnalyzeError::Analysis("the engine withheld macro uses without an error".into())
                })?;
                read.unavailable.get_or_insert(reason);
                continue;
            };
            read.units += 1;
            for &definition in &uses.skipped {
                read.definition(definition).skipped += 1;
            }
            for &definition in &uses.tested {
                read.definition(definition).tested = true;
            }
            for &(definition, at, offset, produced, written, depth, side_effect) in &uses.expansions
            {
                let at = *files.get(at as usize).ok_or_else(|| {
                    AnalyzeError::Analysis("a macro expansion names no analyzed file".into())
                })?;
                // A call written in an excluded file is not counted.
                let Some(at) = at else { continue };
                let used = self.files[file as usize].profiles[profile].definition(definition);
                let call = Call {
                    produced,
                    written,
                    depth,
                    side_effect,
                };
                if *used.calls.entry((at, offset)).or_insert(call) != call {
                    used.calls_dependent = true;
                }
            }
            for (references, unresolved) in [
                (&uses.references, false),
                (&uses.unresolved_expansions, true),
            ] {
                for &[definition, at, offset] in references {
                    let at = *files.get(at as usize).ok_or_else(|| {
                        AnalyzeError::Analysis("a macro reference names no analyzed file".into())
                    })?;
                    // A reference written in an excluded file is not counted.
                    let Some(at) = at else { continue };
                    let used = self.files[file as usize].profiles[profile].definition(definition);
                    if unresolved {
                        used.unresolved_expansions.insert((at, offset));
                    } else {
                        used.references.insert((at, offset));
                    }
                }
            }
        }
        if withheld.is_none() {
            self.observe_coupling(profile, files, uses);
        }
        Ok(())
    }

    /// ADR-060: the other files whose definitions one unit with an E
    /// referenced from each of its analyzed files' positions (`#if`
    /// expressions and replacement lists included, ADR-026).
    fn observe_coupling(
        &mut self,
        profile: usize,
        files: &[Option<u32>],
        uses: &[Option<&MacroUses>],
    ) {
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
            let seen = &mut self.files[file as usize].profiles[profile].coupled;
            if at == 0 {
                seen.own = Some(set);
            } else {
                match &seen.read {
                    None => seen.read = Some(set),
                    Some(first) => seen.read_dependent |= *first != set,
                }
            }
        }
    }

    /// ADR-035: the include directives one unit of profile number `profile`
    /// processed. `files` are its analyzed files as in
    /// [`observe_unit`](Self::observe_unit), `nodes` the same files' numbers
    /// also for the excluded ones (an edge may point to one), and `includes`
    /// their directives (all `None` when an error withheld the unit's E, for
    /// `withheld`). Units come in input order.
    pub(crate) fn observe_includes(
        &mut self,
        profile: usize,
        files: &[Option<u32>],
        nodes: &[u32],
        includes: &[Option<&[Include]>],
        withheld: Option<EffectiveUnavailableReason>,
    ) -> Result<(), AnalyzeError> {
        if let Some(reason) = withheld {
            self.failed[profile].get_or_insert(reason);
        }
        for (file, includes) in files.iter().zip(includes) {
            // The directives of an excluded file are not recorded.
            let Some(file) = *file else { continue };
            let Some(includes) = includes else {
                if withheld.is_none() {
                    return Err(AnalyzeError::Analysis(
                        "the engine withheld include directives without an error".into(),
                    ));
                }
                continue;
            };
            for include in *includes {
                let target = match &include.target {
                    IncludeTarget::File(index) => {
                        Node::File(*nodes.get(*index as usize).ok_or_else(|| {
                            AnalyzeError::Analysis("an include names no analyzed file".into())
                        })?)
                    }
                    IncludeTarget::External(name) => Node::External(self.external(name)),
                };
                self.files[file as usize].profiles[profile]
                    .includes
                    .insert((include.position, target));
            }
        }
        Ok(())
    }

    /// The number of an external node's name.
    fn external(&mut self, name: &str) -> u32 {
        if let Some(id) = self.external_ids.get(name) {
            return *id;
        }
        let id = u32::try_from(self.externals.len()).expect("fewer than 2^32 names");
        self.external_ids.insert(name.to_owned(), id);
        self.externals.push(name.to_owned());
        id
    }

    /// The points of one function, as the unit (or units) that decide its E
    /// in profile number `profile` give them (`file` already a file number).
    pub(crate) fn add_points(&mut self, profile: usize, points: &[MacroPoints]) {
        for point in points {
            let definition =
                self.files[point.file as usize].profiles[profile].definition(point.definition);
            definition.resolved_points += point.resolved;
            definition.unresolved_points += point.unresolved;
            definition.statements += point.statements;
            definition.expressions += point.expressions;
            definition.continuations += point.continuations;
        }
    }

    /// The units that compile one function attribute different `part`s to the
    /// definition (ADR-026 supplement, ADR-030).
    pub(crate) fn dependent(&mut self, profile: usize, file: u32, definition: u32, part: Part) {
        let definition = self.files[file as usize].profiles[profile].definition(definition);
        match part {
            Part::Points => definition.dependent = true,
            Part::Statements => definition.statements_dependent = true,
            Part::Expressions => definition.expressions_dependent = true,
            Part::Continuations => definition.continuations_dependent = true,
        }
    }

    /// The file `path` is stored as the `ordinal`th with definitions `ids`
    /// and file values `values`.
    pub(crate) fn stored(
        &mut self,
        path: &str,
        ordinal: usize,
        ids: Vec<String>,
        values: &[MetricValue],
    ) -> Result<(), AnalyzeError> {
        if self.profiles.is_empty() {
            return Ok(());
        }
        let counted = self
            .profiles
            .iter()
            .map(|profile| {
                function_count_e(values, profile).ok_or_else(|| {
                    AnalyzeError::Analysis(format!("{path}: no FUNCTION_COUNT in E for {profile}"))
                })
            })
            .collect::<Result<_, _>>()?;
        let file = self.file(path);
        self.files[file as usize].stored = Some(Stored {
            ordinal,
            path: path.to_owned(),
            ids,
            counted,
        });
        Ok(())
    }

    /// The values of every stored file's definitions, and its include values
    /// and edges, file by file.
    pub(crate) fn into_values(self) -> impl Iterator<Item = Result<FileMacroValues, AnalyzeError>> {
        let graphs: Vec<Graph> = (0..self.profiles.len())
            .map(|profile| {
                Graph::new(
                    self.files
                        .iter()
                        .map(|file| {
                            let mut targets: Vec<Node> = file.profiles[profile]
                                .includes
                                .iter()
                                .map(|&(_, target)| target)
                                .collect();
                            targets.sort_unstable();
                            targets.dedup();
                            targets
                        })
                        .collect(),
                )
            })
            .collect();
        let paths: Vec<String> = self.files.iter().map(|file| file.path.clone()).collect();
        let Self {
            profiles,
            files,
            externals,
            failed,
            ..
        } = self;
        files
            .into_iter()
            .enumerate()
            .filter_map(move |(number, file)| {
                let Stored {
                    ordinal,
                    path,
                    ids,
                    counted,
                } = file.stored?;
                let number = u32::try_from(number).expect("fewer than 2^32 files");
                let values = || -> Result<_, AnalyzeError> {
                    let mut values = profiles
                        .iter()
                        .zip(&file.profiles)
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
                    for (index, (profile, read)) in profiles.iter().zip(&file.profiles).enumerate()
                    {
                        let readings =
                            include_readings(read, failed[index], &graphs[index], number);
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
                        includes.extend(read.includes.iter().map(|&(position, target)| {
                            let (target, target_kind) = match target {
                                Node::File(file) => {
                                    (&paths[file as usize], IncludeTargetKind::File)
                                }
                                Node::External(name) => {
                                    (&externals[name as usize], IncludeTargetKind::External)
                                }
                            };
                            IncludeRecord {
                                build_profile_id: profile.clone(),
                                position,
                                target: target.clone(),
                                target_kind,
                            }
                        }));
                    }
                    let definitions = definition_values(&profiles, &file.profiles, &ids)?;
                    Ok(FileMacroValues {
                        ordinal,
                        path: path.clone(),
                        file: values,
                        definitions,
                        includes,
                    })
                };
                Some(values())
            })
    }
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
/// also when any unit of the profile (`failed`: the first) withheld its E.
fn include_readings(
    read: &ProfileUse,
    failed: Option<EffectiveUnavailableReason>,
    graph: &Graph,
    file: u32,
) -> [Reading; 5] {
    let all = |availability, reason| [(); 5].map(|()| Reading::unavailable(availability, reason));
    if !read.read {
        return all(
            Availability::NotAvailable,
            UnavailableReason::MissingBuildProfile,
        );
    }
    if let Some(reason) = read.unavailable {
        let (availability, reason) = unavailable(reason);
        return all(availability, reason);
    }
    let count = |count: usize| Reading::available((count as i64).into());
    let positions: BTreeSet<_> = read
        .includes
        .iter()
        .map(|&(position, _)| position)
        .collect();
    let [recursive, fan_in, circular] = match failed {
        Some(reason) => {
            let (availability, reason) = unavailable(reason);
            [(); 3].map(|()| Reading::unavailable(availability, reason))
        }
        None => [
            count(graph.reachable(file)),
            count(graph.fan_in(file) as usize),
            count(usize::from(graph.circular(file))),
        ],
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
/// a failed unit that read it, then any failed unit of the profile (`failed`:
/// the first, which may have stopped before reading it), gives its reason.
fn header_coupling(read: &ProfileUse, failed: Option<EffectiveUnavailableReason>) -> Reading {
    if !read.read {
        return Reading::unavailable(
            Availability::NotAvailable,
            UnavailableReason::MissingBuildProfile,
        );
    }
    if let Some(reason) = read.unavailable.or(failed) {
        let (availability, reason) = unavailable(reason);
        return Reading::unavailable(availability, reason);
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
    let set = match (&coupled.own, &coupled.read) {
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
    Ok(Reading::available((set.len() as i64).into()))
}

/// ADR-032 `M_UNUSED_COUNT` of a file with `definitions` definitions in one
/// profile: those the profile does not skip that no unit referenced or tested.
/// Unavailable as their `M_REFERENCE_COUNT` is.
fn unused(read: &ProfileUse, definitions: usize) -> Reading {
    if !read.read {
        return Reading::unavailable(
            Availability::NotAvailable,
            UnavailableReason::MissingBuildProfile,
        );
    }
    if let Some(reason) = read.unavailable {
        let (availability, reason) = unavailable(reason);
        return Reading::unavailable(availability, reason);
    }
    let unused = (0..definitions)
        .filter(|&index| {
            read.definitions.get(index).is_none_or(|used| {
                used.skipped != read.units && used.references.is_empty() && !used.tested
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
    let unused = DefinitionUse::default();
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
fn readings(read: &ProfileUse, used: &DefinitionUse) -> [Reading; 11] {
    let all = |availability, reason| [(); 11].map(|()| Reading::unavailable(availability, reason));
    if !read.read {
        return all(
            Availability::NotAvailable,
            UnavailableReason::MissingBuildProfile,
        );
    }
    if let Some(reason) = read.unavailable {
        let (availability, reason) = unavailable(reason);
        return all(availability, reason);
    }
    // Every unit that read the file skipped the definition's arm.
    if used.skipped == read.units {
        return all(
            Availability::NotApplicable,
            UnavailableReason::NotApplicable,
        );
    }
    let count = |set: &BTreeSet<Position>| Reading::available((set.len() as i64).into());
    let dependent = || {
        Reading::unavailable(
            Availability::Unknown,
            UnavailableReason::TranslationUnitDependent,
        )
    };
    let denominator = used.resolved_points + used.unresolved_points;
    let (coverage, control) = if used.dependent {
        (dependent(), dependent())
    } else {
        (
            ratio(used.resolved_points, denominator),
            Reading::available(used.resolved_points.into()),
        )
    };
    let [tokens, expansion_ratio, depth, side_effects] = if used.calls_dependent {
        [dependent(), dependent(), dependent(), dependent()]
    } else {
        let calls = used.calls.values();
        let produced: u64 = calls.clone().map(|call| call.produced).sum();
        let written: u64 = calls.clone().map(|call| u64::from(call.written)).sum();
        let deepest = calls.clone().map(|call| call.depth).max().unwrap_or(0);
        let side_effects = calls.filter(|call| call.side_effect).count();
        let produced = i64::try_from(produced).expect("fewer than 2^63 tokens");
        let written = i64::try_from(written).expect("fewer than 2^63 tokens");
        [
            Reading::available(produced.into()),
            ratio(produced, written),
            Reading::available(i64::from(deepest).into()),
            Reading::available((side_effects as i64).into()),
        ]
    };
    let contribution = |dependent_part: bool, count: i64| {
        if dependent_part {
            dependent()
        } else {
            Reading::available(count.into())
        }
    };
    [
        count(&used.references),
        count(&used.unresolved_expansions),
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

/// What the units of one function may attribute differently to a definition,
/// each on its own: the ADR-026 points, the ADR-030 statements, the ADR-030
/// operator expressions, the ADR-043 return, break, continue and goto
/// statements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Points,
    Statements,
    Expressions,
    Continuations,
}

/// The points of one header function as the units that compile it give them
/// (each distinct list once): those every unit agrees on (a part the units
/// disagree on is 0), and the definitions and parts the units attribute
/// differently (ADR-026 supplement, ADR-030).
pub(crate) fn agreed_points(
    distinct: &[Vec<MacroPoints>],
) -> (Vec<MacroPoints>, Vec<(u32, u32, Part)>) {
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
            dependent.push((key.0, key.1, Part::Points));
        }
        if given.iter().any(|p| p.2 != first.2) {
            point.statements = 0;
            dependent.push((key.0, key.1, Part::Statements));
        }
        if given.iter().any(|p| p.3 != first.3) {
            point.expressions = 0;
            dependent.push((key.0, key.1, Part::Expressions));
        }
        if given.iter().any(|p| p.4 != first.4) {
            point.continuations = 0;
            dependent.push((key.0, key.1, Part::Continuations));
        }
        agreed.push(point);
    }
    (agreed, dependent)
}
