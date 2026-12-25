//! ADR-026: the per-profile values of the macro definitions. A definition's
//! references come from every translation unit that read its file, also units
//! analyzed after the file was stored, so the values are written once every
//! unit has been analyzed. Only the reference positions and counts, and per
//! source call position one (produced, written, depth, side effect) (ADR-029,
//! ADR-032), are kept per definition, never output records (ADR-015). The
//! file's `M_UNUSED_COUNT` (ADR-032) depends on those references, so it is
//! written with them.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use lcm_core::{Availability, EntityKind, MetricValue, Scope, UnavailableReason};
use lcm_cpp_bridge::{EffectiveUnavailableReason, MacroPoints, MacroUses};

use crate::analyze::{AnalyzeError, build_metric, unavailable};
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

/// A file whose definitions the units used, or that was stored.
struct FileUse {
    /// The stored file: its position, its path and its definitions' IDs.
    stored: Option<(usize, String, Vec<String>)>,
    profiles: Vec<ProfileUse>,
}

/// The analyzed files' definitions, as the units of each profile used them.
pub(crate) struct MacroLedger {
    profiles: Vec<String>,
    ids: HashMap<String, u32>,
    files: Vec<FileUse>,
}

/// The per-profile values of one stored file's definitions, and the file's
/// own values that depend on them.
pub(crate) struct FileMacroValues {
    pub(crate) ordinal: usize,
    pub(crate) path: String,
    /// The file's `M_UNUSED_COUNT` in profile order.
    pub(crate) file: Vec<MetricValue>,
    /// (definition index, its values in profile order).
    pub(crate) definitions: Vec<(usize, Vec<MetricValue>)>,
}

impl MacroLedger {
    pub(crate) fn new(profiles: Vec<String>) -> Self {
        Self {
            profiles,
            ids: HashMap::new(),
            files: Vec::new(),
        }
    }

    /// The number standing for the root-relative `path` in positions and points.
    pub(crate) fn file(&mut self, path: &str) -> u32 {
        if let Some(id) = self.ids.get(path) {
            return *id;
        }
        let id = u32::try_from(self.files.len()).expect("fewer than 2^32 files");
        self.ids.insert(path.to_owned(), id);
        let profiles = self.profiles.len();
        self.files.push(FileUse {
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
        for (file, uses) in files.iter().zip(uses) {
            let Some(file) = *file else { continue };
            let read = &mut self.files[file as usize].profiles[profile];
            read.read = true;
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
        Ok(())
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
        }
    }

    /// The file `path` is stored as the `ordinal`th with definitions `ids`.
    pub(crate) fn stored(&mut self, path: &str, ordinal: usize, ids: Vec<String>) {
        if self.profiles.is_empty() {
            return;
        }
        let file = self.file(path);
        self.files[file as usize].stored = Some((ordinal, path.to_owned(), ids));
    }

    /// The values of every stored file's definitions, file by file.
    pub(crate) fn into_values(self) -> impl Iterator<Item = Result<FileMacroValues, AnalyzeError>> {
        let profiles = self.profiles;
        self.files.into_iter().filter_map(move |file| {
            let (ordinal, path, ids) = file.stored?;
            let values = || -> Result<_, AnalyzeError> {
                let unused = profiles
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
                    .collect::<Result<_, _>>()?;
                let definitions = definition_values(&profiles, &file.profiles, &ids)?;
                Ok(FileMacroValues {
                    ordinal,
                    path: path.clone(),
                    file: unused,
                    definitions,
                })
            };
            Some(values())
        })
    }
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
const METRICS: [&str; 10] = [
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
];

/// ADR-026/029/030/032: no unit read the file, a unit that read it failed (the
/// first one's reason), every unit skipped the definition, or the counts.
fn readings(read: &ProfileUse, used: &DefinitionUse) -> [Reading; 10] {
    let all = |availability, reason| [(); 10].map(|()| Reading::unavailable(availability, reason));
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
/// operator expressions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Points,
    Statements,
    Expressions,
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
                .map_or((0, 0, 0, 0), |point| {
                    (
                        point.resolved,
                        point.unresolved,
                        point.statements,
                        point.expressions,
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
        agreed.push(point);
    }
    (agreed, dependent)
}
