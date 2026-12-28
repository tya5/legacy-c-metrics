//! ADR-024: the files under the root that the analyzed translation units read,
//! and what each unit observed in them. Each unit's observations are merged as
//! it is analyzed, so only one merged record per header and profile is kept,
//! not the units' results.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use lcm_core::SourceRange;
use lcm_cpp_bridge::{
    EffectiveMeasurement, EffectiveOnlyFunction, EffectiveUnavailableReason, HeaderEffects,
    Interrupt, MacroPoints, ProfileStatus, RecordEffect, TypeDeclarations, VariableDefinition,
    WrittenBraces,
};

use crate::analyze::AnalyzeError;

/// ADR-059: the E values of a record: `TYPE_MEMBER_COUNT`,
/// `TYPE_POINTER_INDIRECTION_MAX`, `TYPE_ARRAY_DIMENSION_MAX`,
/// `TYPE_NESTING_DEPTH` and (ADR-064) `BIT_FIELD_COUNT`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct RecordShape {
    pub(crate) members: i64,
    pub(crate) pointers: i64,
    pub(crate) dimensions: i64,
    pub(crate) nesting: i64,
    pub(crate) bit_fields: i64,
}

impl From<&RecordEffect> for RecordShape {
    fn from(record: &RecordEffect) -> Self {
        Self {
            members: record.member_count,
            pointers: record.pointer_indirection_max,
            dimensions: record.array_dimension_max,
            nesting: record.nesting_depth,
            bit_fields: record.bit_field_count,
        }
    }
}

/// One value as the translation units of one profile gave it (ADR-024).
pub(crate) struct Agreement<T> {
    /// The first unavailability, in translation-unit order: the unit's position
    /// in the input and the reason.
    unavailable: Option<(usize, EffectiveUnavailableReason)>,
    /// Each distinct value with the units that gave it (their input ordinals),
    /// in first-seen order.
    values: Vec<(T, Vec<u32>)>,
}

impl<T> Default for Agreement<T> {
    fn default() -> Self {
        Self {
            unavailable: None,
            values: Vec::new(),
        }
    }
}

/// What the units of one profile establish for one value.
pub(crate) enum Verdict<'a, T> {
    /// Every unit that compiled it gave this value.
    Agreed(&'a T),
    /// A unit could not give it; the first such unit's reason.
    Unavailable(EffectiveUnavailableReason),
    /// The units gave these different values (each with its units, as input
    /// ordinals).
    Dependent(&'a [(T, Vec<u32>)]),
    /// No unit compiled it: every unit skipped its arm.
    NotApplicable,
}

impl<T: PartialEq> Agreement<T> {
    fn unavailable(&mut self, ordinal: usize, reason: EffectiveUnavailableReason) {
        if self.unavailable.is_none() {
            self.unavailable = Some((ordinal, reason));
        }
    }

    pub(crate) fn value(&mut self, ordinal: usize, value: T) {
        let unit = unit_number(ordinal);
        match self.values.iter_mut().find(|(seen, _)| *seen == value) {
            Some((_, units)) => units.push(unit),
            None => self.values.push((value, vec![unit])),
        }
    }

    /// Unavailability comes first, since agreement cannot be confirmed without
    /// it: the earlier of this value's own and `withheld` (a unit whose error
    /// withheld every E it would have given).
    pub(crate) fn verdict(
        &self,
        withheld: Option<(usize, EffectiveUnavailableReason)>,
    ) -> Verdict<'_, T> {
        let first = match (self.unavailable, withheld) {
            (Some(own), Some(unit)) => Some(if own.0 <= unit.0 { own } else { unit }),
            (own, unit) => own.or(unit),
        };
        match (first, self.values.as_slice()) {
            (Some((_, reason)), _) => Verdict::Unavailable(reason),
            (None, []) => Verdict::NotApplicable,
            (None, [(value, _)]) => Verdict::Agreed(value),
            (None, values) => Verdict::Dependent(values),
        }
    }
}

impl Agreement<EffectiveMeasurement> {
    /// A unit's E of one function: a skipped arm is no observation.
    fn observe(&mut self, ordinal: usize, effective: &EffectiveMeasurement) {
        match effective {
            EffectiveMeasurement::Unavailable {
                reason: EffectiveUnavailableReason::NotApplicable,
            } => {}
            EffectiveMeasurement::Unavailable { reason } => self.unavailable(ordinal, *reason),
            available => self.value(ordinal, available.clone()),
        }
    }
}

impl Agreement<bool> {
    /// ADR-051: whether a unit that compiled a definition (it has an E, or its
    /// structure is unresolved: the functions `FUNCTION_COUNT` counts) gave it
    /// internal linkage.
    fn observe_linkage(
        &mut self,
        ordinal: usize,
        effective: &EffectiveMeasurement,
        internal: bool,
    ) {
        if matches!(
            effective,
            EffectiveMeasurement::Available { .. }
                | EffectiveMeasurement::Unavailable {
                    reason: EffectiveUnavailableReason::UnresolvedEffectiveStructure
                }
        ) {
            self.value(ordinal, internal);
        }
    }
}

/// One source function of a header in one profile.
#[derive(Default)]
pub(crate) struct FunctionUse {
    pub(crate) effective: Agreement<EffectiveMeasurement>,
    /// ADR-051: whether the units that compiled it gave it internal linkage.
    pub(crate) internal: Agreement<bool>,
    /// ADR-068: what the units that compiled it say about it being an
    /// interrupt handler, whatever its E.
    pub(crate) interrupt: Agreement<Interrupt>,
    /// ADR-022: the distinct Clang names the units gave it.
    pub(crate) names: Vec<String>,
    /// ADR-027, ADR-058: the units (input ordinals, in input order) that had
    /// it in an arm they did not skip.
    pub(crate) compiled: Vec<u32>,
    /// ADR-026: the distinct points per macro definition that the units with
    /// an E gave it.
    pub(crate) points: Vec<Vec<MacroPoints>>,
}

/// A unit as the agreements and the unit lists name it: the position of its
/// file in the input.
fn unit_number(ordinal: usize) -> u32 {
    u32::try_from(ordinal).expect("fewer than 2^32 input files")
}

/// A unit's points of one function, kept when the unit gave it an E.
fn observe_points(
    distinct: &mut Vec<Vec<MacroPoints>>,
    effective: &EffectiveMeasurement,
    points: &[MacroPoints],
) {
    if matches!(effective, EffectiveMeasurement::Available { .. })
        && !distinct.iter().any(|seen| seen == points)
    {
        distinct.push(points.to_vec());
    }
}

/// How an `effective_only` definition of a header is identified (ADR-022,
/// ADR-024): by its written braces across the profiles, or, when they come from
/// a macro expansion, within one profile by where that expansion starts and the
/// name it defines.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum OnlyKey {
    Written(WrittenBraces),
    Generated { start: [u32; 2], name: String },
}

/// One `effective_only` definition of a header in one profile.
pub(crate) struct OnlyUse {
    pub(crate) key: OnlyKey,
    /// As the first unit that defines it gives them.
    pub(crate) name: String,
    pub(crate) source_range: SourceRange,
    pub(crate) effective: Agreement<EffectiveMeasurement>,
    /// ADR-051, as for [`FunctionUse::internal`].
    pub(crate) internal: Agreement<bool>,
    /// ADR-068, as for [`FunctionUse::interrupt`].
    pub(crate) interrupt: Agreement<Interrupt>,
    pub(crate) names: Vec<String>,
    pub(crate) points: Vec<Vec<MacroPoints>>,
    /// ADR-058: the units (input ordinals) that compiled it.
    pub(crate) compiled: Vec<u32>,
}

/// What the translation units of one profile observed in one header.
pub(crate) struct HeaderProfile {
    /// The input ordinals of the units that read the header, in analysis order.
    pub(crate) translation_units: Vec<u32>,
    /// A unit that read the header is `partial`: an error withheld its E.
    pub(crate) partial: bool,
    /// The first unit whose error withheld its E, and why.
    pub(crate) withheld: Option<(usize, EffectiveUnavailableReason)>,
    /// Aligned with the header's S functions.
    pub(crate) functions: Vec<FunctionUse>,
    pub(crate) effective_only: Vec<OnlyUse>,
    pub(crate) unresolved_expansions: Agreement<i64>,
    /// ADR-051: the external-linkage variable definitions the units found in
    /// the header.
    pub(crate) variables: Agreement<Vec<VariableDefinition>>,
    /// ADR-059: the E shape of each struct/union definition the units read in
    /// the header, by where its keyword is spelled; a definition no unit read
    /// has no entry.
    pub(crate) records: BTreeMap<[u32; 2], Agreement<RecordShape>>,
    /// ADR-064: the integer declarations written in the header, by unit.
    pub(crate) type_declarations: Agreement<TypeDeclarations>,
    /// ADR-027: the arms any unit selected (a union, not an agreement).
    pub(crate) selected_arms: BTreeSet<u32>,
    /// ADR-063: the distinct sets of arms the units selected, one set per
    /// unit (all its readings together).
    pub(crate) arm_sets: BTreeSet<BTreeSet<u32>>,
    /// ADR-027: the names any unit evaluated as 0 in the file's conditions.
    pub(crate) undefined_macros: BTreeSet<String>,
    /// ADR-032: the definitions any unit processed as a redefinition.
    pub(crate) redefined: BTreeSet<u32>,
}

/// One header: the bytes every unit read, and each profile's observations
/// (`None` where no unit of the profile read it).
pub(crate) struct HeaderUse {
    pub(crate) sha256: String,
    pub(crate) profiles: Vec<Option<HeaderProfile>>,
}

/// The headers read so far, by root-relative path.
pub(crate) struct Headers {
    profiles: usize,
    files: BTreeMap<String, HeaderUse>,
}

/// One translation unit's result, as the header observations need it.
pub(crate) struct Unit<'a> {
    /// The unit's position in the input.
    pub(crate) ordinal: usize,
    /// Root-relative.
    pub(crate) path: &'a str,
    pub(crate) status: ProfileStatus,
    /// Why an error withheld the unit's E, if it did.
    pub(crate) withheld: Option<EffectiveUnavailableReason>,
}

impl Headers {
    pub(crate) fn new(profiles: usize) -> Self {
        Self {
            profiles,
            files: BTreeMap::new(),
        }
    }

    /// Merge what `unit` of profile number `profile` observed in the headers it
    /// read. Units are observed in input order.
    pub(crate) fn observe(
        &mut self,
        root: &Path,
        profile: usize,
        unit: &Unit,
        headers: Vec<HeaderEffects>,
    ) -> Result<(), AnalyzeError> {
        for header in headers {
            let relative = root_relative(root, Path::new(&header.path)).ok_or_else(|| {
                AnalyzeError::Analysis(format!(
                    "{}: the engine reported {} as a header under the root",
                    unit.path, header.path
                ))
            })?;
            let profiles = self.profiles;
            let file = self
                .files
                .entry(relative.clone())
                .or_insert_with(|| HeaderUse {
                    sha256: header.sha256.clone(),
                    profiles: (0..profiles).map(|_| None).collect(),
                });
            if file.sha256 != header.sha256 {
                return Err(changed(&relative));
            }
            let merged = file.profiles[profile].get_or_insert_with(|| HeaderProfile {
                translation_units: Vec::new(),
                partial: false,
                withheld: None,
                functions: (0..header.functions.len())
                    .map(|_| FunctionUse::default())
                    .collect(),
                effective_only: Vec::new(),
                unresolved_expansions: Agreement::default(),
                variables: Agreement::default(),
                records: BTreeMap::new(),
                type_declarations: Agreement::default(),
                selected_arms: BTreeSet::new(),
                arm_sets: BTreeSet::new(),
                undefined_macros: BTreeSet::new(),
                redefined: BTreeSet::new(),
            });
            if merged.functions.len() != header.functions.len() {
                return Err(changed(&relative));
            }
            merged.translation_units.push(unit_number(unit.ordinal));
            merged.partial |= unit.status == ProfileStatus::Partial;
            if let Some(reason) = unit.withheld
                && merged.withheld.is_none()
            {
                merged.withheld = Some((unit.ordinal, reason));
            }
            for (function, effect) in merged.functions.iter_mut().zip(&header.functions) {
                function.effective.observe(unit.ordinal, &effect.effective);
                function.internal.observe_linkage(
                    unit.ordinal,
                    &effect.effective,
                    effect.internal_linkage,
                );
                if let Some(interrupt) = &effect.interrupt {
                    function.interrupt.value(unit.ordinal, interrupt.clone());
                }
                if let Some(name) = &effect.name {
                    remember(&mut function.names, name);
                }
                if !skipped(&effect.effective) {
                    function.compiled.push(unit_number(unit.ordinal));
                }
                observe_points(
                    &mut function.points,
                    &effect.effective,
                    &effect.macro_points,
                );
            }
            for function in &header.effective_only {
                observe_only(&mut merged.effective_only, unit, function);
            }
            merged
                .selected_arms
                .extend(header.selected_arms.iter().flatten());
            if let Some(arms) = &header.selected_arms {
                merged.arm_sets.insert(arms.iter().copied().collect());
            }
            merged
                .undefined_macros
                .extend(header.undefined_macros.into_iter().flatten());
            merged.redefined.extend(
                header
                    .macros
                    .iter()
                    .flat_map(|uses| uses.redefined.iter().copied()),
            );
            match (header.variable_definitions, unit.withheld) {
                (Some(variables), _) => merged.variables.value(unit.ordinal, variables),
                (None, Some(reason)) => merged.variables.unavailable(unit.ordinal, reason),
                (None, None) => {
                    return Err(AnalyzeError::Analysis(format!(
                        "{}: the engine withheld the variables of {relative} without an error",
                        unit.path
                    )));
                }
            }
            match (&header.records, unit.withheld) {
                (Some(records), _) => {
                    for record in records {
                        merged
                            .records
                            .entry(record.position)
                            .or_default()
                            .value(unit.ordinal, record.into());
                    }
                }
                (None, Some(_)) => {}
                (None, None) => {
                    return Err(AnalyzeError::Analysis(format!(
                        "{}: the engine withheld the records of {relative} without an error",
                        unit.path
                    )));
                }
            }
            match (header.type_declarations, unit.withheld) {
                (Some(types), _) => merged.type_declarations.value(unit.ordinal, types),
                (None, Some(reason)) => merged.type_declarations.unavailable(unit.ordinal, reason),
                (None, None) => {
                    return Err(AnalyzeError::Analysis(format!(
                        "{}: the engine withheld the type declarations of {relative} without an error",
                        unit.path
                    )));
                }
            }
            match (header.unresolved_expansion_count, unit.withheld) {
                (Some(count), _) => merged.unresolved_expansions.value(unit.ordinal, count),
                (None, Some(reason)) => merged
                    .unresolved_expansions
                    .unavailable(unit.ordinal, reason),
                (None, None) => {
                    return Err(AnalyzeError::Analysis(format!(
                        "{}: the engine withheld E of {relative} without an error",
                        unit.path
                    )));
                }
            }
        }
        Ok(())
    }

    /// The observations of one file, if a unit read it.
    pub(crate) fn take(&mut self, relative: &str) -> Option<HeaderUse> {
        self.files.remove(relative)
    }

    /// The files read, by path, with their observations.
    pub(crate) fn into_files(self) -> impl Iterator<Item = (String, HeaderUse)> {
        self.files.into_iter()
    }
}

fn observe_only(records: &mut Vec<OnlyUse>, unit: &Unit, function: &EffectiveOnlyFunction) {
    let key = match function.braces {
        Some(braces) => OnlyKey::Written(braces),
        None => OnlyKey::Generated {
            start: function.source_range.start,
            name: function.name.clone(),
        },
    };
    let record = match records.iter().position(|record| record.key == key) {
        Some(index) => &mut records[index],
        None => {
            records.push(OnlyUse {
                key,
                name: function.name.clone(),
                source_range: function.source_range,
                effective: Agreement::default(),
                internal: Agreement::default(),
                interrupt: Agreement::default(),
                names: Vec::new(),
                points: Vec::new(),
                compiled: Vec::new(),
            });
            records.last_mut().expect("pushed above")
        }
    };
    record.effective.observe(unit.ordinal, &function.effective);
    record
        .internal
        .observe_linkage(unit.ordinal, &function.effective, function.internal_linkage);
    record
        .interrupt
        .value(unit.ordinal, function.interrupt.clone());
    remember(&mut record.names, &function.name);
    if !skipped(&function.effective) {
        record.compiled.push(unit_number(unit.ordinal));
    }
    observe_points(
        &mut record.points,
        &function.effective,
        &function.macro_points,
    );
}

/// The unit had the function in an arm it skipped (ADR-016).
pub(crate) fn skipped(effective: &EffectiveMeasurement) -> bool {
    matches!(
        effective,
        EffectiveMeasurement::Unavailable {
            reason: EffectiveUnavailableReason::NotApplicable
        }
    )
}

fn remember(names: &mut Vec<String>, name: &str) {
    if !names.iter().any(|seen| seen == name) {
        names.push(name.to_owned());
    }
}

fn changed(relative: &str) -> AnalyzeError {
    AnalyzeError::Analysis(format!("{relative} changed during the analysis"))
}

/// The root-relative path (POSIX separators) of an existing file under `root`
/// (symlinks resolved), or `None`.
pub(crate) fn root_relative(root: &Path, path: &Path) -> Option<String> {
    let canonical = path.canonicalize().ok()?;
    canonical
        .strip_prefix(root)
        .ok()?
        .components()
        .map(|component| component.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()
        .map(|parts| parts.join("/"))
}
