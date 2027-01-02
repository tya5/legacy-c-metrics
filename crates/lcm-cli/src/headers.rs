//! ADR-024: the files under the root that the analyzed translation units read,
//! and what each unit observed in them. Each unit's observations are kept in the
//! analysis's work tables as it is analyzed (ADR-072), once per distinct
//! content, with the order of the units; the agreed values of a header are made
//! from them when the header is taken, by merging the units in that order, so
//! only one header's merged record exists at a time.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use lcm_core::SourceRange;
use lcm_cpp_bridge::{
    ClangDefinition, EffectiveMeasurement, EffectiveUnavailableReason, EnumEffect, HeaderEffects,
    Interrupt, MacroPoints, ProfileStatus, RecordEffect, RecordLayout, TypeDeclarations,
    VariableDefinition, WrittenBraces,
};

use lcm_storage::{HeaderUnit, Scratch};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::analyze::AnalyzeError;
use crate::fingerprints::CompiledUse;
use crate::layouts::EnumUse;
use crate::macros::{reason_code, reason_from_code};
use crate::variables::VariableUse;

/// ADR-059: the E values of a record: `TYPE_MEMBER_COUNT`,
/// `TYPE_POINTER_INDIRECTION_MAX`, `TYPE_ARRAY_DIMENSION_MAX`,
/// `TYPE_NESTING_DEPTH` and (ADR-064) `BIT_FIELD_COUNT`.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

/// What the units of one profile gave one struct/union definition. The shape
/// and the layout are agreed on apart: units that differ only in the layout
/// (ADR-080) leave the shape's values available.
#[derive(Default)]
pub(crate) struct RecordUse {
    pub(crate) shape: Agreement<RecordShape>,
    pub(crate) layout: Agreement<RecordLayout>,
}

impl RecordUse {
    pub(crate) fn value(&mut self, ordinal: usize, shape: RecordShape, layout: &RecordLayout) {
        self.shape.value(ordinal, shape);
        self.layout.value(ordinal, layout.clone());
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

    /// Each distinct value, in first-seen order.
    pub(crate) fn distinct(&self) -> impl Iterator<Item = &T> {
        self.values.iter().map(|(value, _)| value)
    }

    /// How many units gave a value.
    pub(crate) fn given(&self) -> usize {
        self.values.iter().map(|(_, units)| units.len()).sum()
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

impl<T: PartialEq + Clone> Agreement<T> {
    /// What a unit's definitions of one function say (`of`): nothing when the
    /// unit compiled none, no one value when it read the function several times
    /// and they differ (ADR-083).
    fn observe_definitions(
        &mut self,
        ordinal: usize,
        definitions: &[ClangDefinition],
        of: fn(&ClangDefinition) -> &T,
    ) {
        match one_value(definitions, of) {
            Ok(None) => {}
            Ok(Some(value)) => self.value(ordinal, value.clone()),
            Err(reason) => self.unavailable(ordinal, reason),
        }
    }
}

/// What the definitions a unit gave one function agree on (`None`: it compiled
/// none), or why there is no one value (ADR-083).
pub(crate) fn one_value<T: PartialEq>(
    definitions: &[ClangDefinition],
    of: fn(&ClangDefinition) -> &T,
) -> Result<Option<&T>, EffectiveUnavailableReason> {
    let mut values = definitions.iter().map(of);
    let first = values.next();
    if values.all(|value| Some(value) == first) {
        Ok(first)
    } else {
        Err(EffectiveUnavailableReason::InclusionDependent)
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
    pub(crate) points: Points,
    /// ADR-119.
    pub(crate) fingerprints: CompiledUse,
}

/// ADR-026: the points per macro definition a header function got.
#[derive(Default)]
pub(crate) struct Points {
    /// The distinct lists of the units (and of each time a unit read it,
    /// ADR-083) that have an E.
    pub(crate) distinct: Vec<Vec<MacroPoints>>,
    /// The lists of each unit that alone gave several.
    pub(crate) within_unit: Vec<Vec<Vec<MacroPoints>>>,
}

impl Points {
    fn observe(&mut self, readings: &[Vec<MacroPoints>]) {
        for points in readings {
            if !self.distinct.contains(points) {
                self.distinct.push(points.clone());
            }
        }
        if readings.len() > 1 && !self.within_unit.iter().any(|seen| seen == readings) {
            self.within_unit.push(readings.to_vec());
        }
    }
}

/// A unit as the agreements and the unit lists name it: the position of its
/// file in the input.
fn unit_number(ordinal: usize) -> u32 {
    u32::try_from(ordinal).expect("fewer than 2^32 input files")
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
    pub(crate) points: Points,
    /// ADR-058: the units (input ordinals) that compiled it.
    pub(crate) compiled: Vec<u32>,
    /// ADR-119.
    pub(crate) fingerprints: CompiledUse,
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
    /// the header, by name and position.
    pub(crate) variables: Agreement<Vec<(String, [u32; 2])>>,
    /// ADR-085: every variable definition the units found in the header, by
    /// name.
    pub(crate) variable_uses: BTreeMap<String, VariableUse>,
    /// ADR-059, ADR-080: the E shape and the layout of each struct/union
    /// definition the units read in the header, by where its keyword is spelled; a definition no unit read
    /// has no entry.
    pub(crate) records: BTreeMap<[u32; 2], RecordUse>,
    /// ADR-107: each `enum` definition the units read in the header, by where
    /// its keyword is written.
    pub(crate) enums: BTreeMap<[u32; 2], EnumUse>,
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

/// The headers read so far: what each unit observed is in the analysis's work
/// tables (ADR-072), and a header's agreed values are made from them, in the
/// order the units were observed, when the header is taken.
pub(crate) struct Headers {
    profiles: usize,
}

/// One translation unit's result, as the header observations need it.
pub(crate) struct Unit {
    /// The unit's position in the input.
    pub(crate) ordinal: usize,
    pub(crate) status: ProfileStatus,
    /// Why an error withheld the unit's E, if it did.
    pub(crate) withheld: Option<EffectiveUnavailableReason>,
}

/// What a unit observed of one function, as the header agreement reads it.
#[derive(Serialize, Deserialize)]
struct FunctionView {
    definitions: Vec<ClangDefinition>,
    effective: EffectiveMeasurement,
    macro_points: Vec<Vec<MacroPoints>>,
    compiled: Vec<String>,
}

/// What a unit observed of one `effective_only` definition.
#[derive(Serialize, Deserialize)]
struct OnlyView {
    braces: Option<WrittenBraces>,
    definitions: Vec<ClangDefinition>,
    source_range: SourceRange,
    effective: EffectiveMeasurement,
    macro_points: Vec<Vec<MacroPoints>>,
    compiled: Vec<String>,
}

/// What one unit observed in one header: the parts of the engine's result
/// that the agreement reads, in the form the work tables keep.
#[derive(Serialize, Deserialize)]
struct View {
    functions: Vec<FunctionView>,
    effective_only: Vec<OnlyView>,
    unresolved_expansion_count: Option<i64>,
    selected_arms: Option<Vec<u32>>,
    undefined_macros: Option<Vec<String>>,
    redefined: Vec<u32>,
    variable_definitions: Option<Vec<VariableDefinition>>,
    records: Option<Vec<([u32; 2], RecordShape, RecordLayout)>>,
    enums: Option<Vec<EnumEffect>>,
    type_declarations: Option<TypeDeclarations>,
}

impl View {
    fn new(header: HeaderEffects) -> Self {
        Self {
            functions: header
                .functions
                .into_iter()
                .map(|effect| FunctionView {
                    definitions: effect.definitions,
                    effective: effect.effective,
                    macro_points: effect.macro_points,
                    compiled: effect.compiled,
                })
                .collect(),
            effective_only: header
                .effective_only
                .into_iter()
                .map(|function| OnlyView {
                    braces: function.braces,
                    definitions: function.definitions,
                    source_range: function.source_range,
                    effective: function.effective,
                    macro_points: function.macro_points,
                    compiled: function.compiled,
                })
                .collect(),
            unresolved_expansion_count: header.unresolved_expansion_count,
            selected_arms: header.selected_arms,
            undefined_macros: header.undefined_macros,
            redefined: header
                .macros
                .iter()
                .flat_map(|uses| uses.redefined.iter().copied())
                .collect(),
            variable_definitions: header.variable_definitions,
            records: header.records.map(|records| {
                records
                    .into_iter()
                    .map(|record| (record.position, (&record).into(), record.layout))
                    .collect()
            }),
            enums: header.enums,
            type_declarations: header.type_declarations,
        }
    }
}

/// A writer that hashes what is serialized into it.
struct Hashing(Sha256);

impl std::io::Write for Hashing {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Headers {
    pub(crate) fn new(profiles: usize) -> Self {
        Self { profiles }
    }

    /// Keep what `unit` of profile number `profile` observed in the headers it
    /// read, each with its path from the root. Units are observed in input
    /// order.
    pub(crate) fn observe<'a>(
        &mut self,
        scratch: &Scratch,
        profile: usize,
        unit: &Unit,
        headers: impl Iterator<Item = (&'a String, HeaderEffects)>,
    ) -> Result<(), AnalyzeError> {
        let profile_number = number(profile);
        for (relative, header) in headers {
            let file = scratch.file(relative)?;
            if !scratch.header_check(
                file,
                &header.sha256,
                profile_number,
                header.functions.len(),
            )? {
                return Err(changed(relative));
            }
            let view = View::new(header);
            let mut hashing = Hashing(Sha256::new());
            serde_json::to_writer(&mut hashing, &view)
                .map_err(|err| AnalyzeError::Analysis(err.to_string()))?;
            let hash: [u8; 32] = hashing.0.finalize().into();
            scratch.header_unit(
                file,
                profile_number,
                &HeaderUnit {
                    ordinal: unit_number(unit.ordinal),
                    partial: unit.status == ProfileStatus::Partial,
                    withheld: unit.withheld.map(reason_code),
                },
                &hash,
                || {
                    serde_json::to_vec(&view)
                        .map_err(|err| lcm_storage::Error::Corrupt(err.to_string()))
                },
            )?;
        }
        Ok(())
    }

    /// The observations of one file, if a unit read it; they are forgotten.
    pub(crate) fn take(
        &mut self,
        scratch: &Scratch,
        relative: &str,
    ) -> Result<Option<HeaderUse>, AnalyzeError> {
        let Some(file) = scratch.find_file(relative)? else {
            return Ok(None);
        };
        let Some(sha256) = scratch.header_sha256(file)? else {
            return Ok(None);
        };
        let mut profiles = Vec::with_capacity(self.profiles);
        for profile in 0..self.profiles {
            profiles.push(replay(scratch, file, number(profile), relative)?);
        }
        scratch.header_remove(file)?;
        Ok(Some(HeaderUse { sha256, profiles }))
    }

    /// Forget the observations of one file.
    pub(crate) fn discard(
        &mut self,
        scratch: &Scratch,
        relative: &str,
    ) -> Result<(), AnalyzeError> {
        if let Some(file) = scratch.find_file(relative)? {
            scratch.header_remove(file)?;
        }
        Ok(())
    }

    /// The paths of the files that were read and not taken, by path.
    pub(crate) fn paths(&self, scratch: &Scratch) -> Result<Vec<String>, AnalyzeError> {
        Ok(scratch.header_paths()?)
    }
}

/// The agreed values of the header `file` in `profile` as the units that read
/// it, in the order they were observed, give them; `None` where none did.
fn replay(
    scratch: &Scratch,
    file: u32,
    profile: u32,
    relative: &str,
) -> Result<Option<HeaderProfile>, AnalyzeError> {
    let mut views: HashMap<i64, View> = HashMap::new();
    let mut merged: Option<HeaderProfile> = None;
    for row in scratch.header_units(file, profile)? {
        let view = match views.entry(row.view) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let body = scratch.header_view(row.view)?;
                entry.insert(
                    serde_json::from_slice(&body)
                        .map_err(|err| AnalyzeError::Analysis(err.to_string()))?,
                )
            }
        };
        let merged = merged.get_or_insert_with(|| HeaderProfile {
            translation_units: Vec::new(),
            partial: false,
            withheld: None,
            functions: (0..view.functions.len())
                .map(|_| FunctionUse::default())
                .collect(),
            effective_only: Vec::new(),
            unresolved_expansions: Agreement::default(),
            variables: Agreement::default(),
            variable_uses: BTreeMap::new(),
            records: BTreeMap::new(),
            enums: BTreeMap::new(),
            type_declarations: Agreement::default(),
            selected_arms: BTreeSet::new(),
            arm_sets: BTreeSet::new(),
            undefined_macros: BTreeSet::new(),
            redefined: BTreeSet::new(),
        });
        let withheld = row.unit.withheld.map(reason_from_code).transpose()?;
        merge(
            merged,
            row.unit.ordinal as usize,
            row.unit.partial,
            withheld,
            view,
            relative,
        )?;
    }
    Ok(merged)
}

/// Merge what the unit with input ordinal `ordinal` observed into the
/// header's values.
fn merge(
    merged: &mut HeaderProfile,
    ordinal: usize,
    partial: bool,
    withheld: Option<EffectiveUnavailableReason>,
    view: &View,
    relative: &str,
) -> Result<(), AnalyzeError> {
    merged.translation_units.push(unit_number(ordinal));
    merged.partial |= partial;
    if let Some(reason) = withheld
        && merged.withheld.is_none()
    {
        merged.withheld = Some((ordinal, reason));
    }
    for (function, effect) in merged.functions.iter_mut().zip(&view.functions) {
        function.effective.observe(ordinal, &effect.effective);
        function
            .internal
            .observe_definitions(ordinal, &effect.definitions, |one| &one.internal_linkage);
        function
            .interrupt
            .observe_definitions(ordinal, &effect.definitions, |one| &one.interrupt);
        remember(&mut function.names, &effect.definitions);
        if !skipped(&effect.effective) {
            function.compiled.push(unit_number(ordinal));
        }
        function.points.observe(&effect.macro_points);
        function
            .fingerprints
            .observe(ordinal, &effect.effective, &effect.compiled);
    }
    for function in &view.effective_only {
        observe_only(&mut merged.effective_only, ordinal, function);
    }
    merged
        .selected_arms
        .extend(view.selected_arms.iter().flatten());
    if let Some(arms) = &view.selected_arms {
        merged.arm_sets.insert(arms.iter().copied().collect());
    }
    merged
        .undefined_macros
        .extend(view.undefined_macros.iter().flatten().cloned());
    merged.redefined.extend(view.redefined.iter().copied());
    let unobserved = |what: &str| {
        AnalyzeError::Analysis(format!(
            "{relative}: a stored view lacks the {what} of a unit without an error"
        ))
    };
    match (&view.variable_definitions, withheld) {
        (Some(variables), _) => {
            merged.variables.value(
                ordinal,
                variables
                    .iter()
                    .filter(|one| !one.internal_linkage)
                    .map(|one| (one.name.clone(), one.position))
                    .collect(),
            );
            for one in variables {
                VariableUse::observe(&mut merged.variable_uses, ordinal, one);
            }
        }
        (None, Some(reason)) => merged.variables.unavailable(ordinal, reason),
        (None, None) => return Err(unobserved("variables")),
    }
    match (&view.records, withheld) {
        (Some(records), _) => {
            for (position, shape, layout) in records {
                merged
                    .records
                    .entry(*position)
                    .or_default()
                    .value(ordinal, *shape, layout);
            }
        }
        (None, Some(_)) => {}
        (None, None) => return Err(unobserved("records")),
    }
    match (&view.enums, withheld) {
        (Some(enums), _) => EnumUse::observe(&mut merged.enums, ordinal, enums),
        (None, Some(_)) => {}
        (None, None) => return Err(unobserved("enums")),
    }
    match (view.type_declarations, withheld) {
        (Some(types), _) => merged.type_declarations.value(ordinal, types),
        (None, Some(reason)) => merged.type_declarations.unavailable(ordinal, reason),
        (None, None) => return Err(unobserved("type declarations")),
    }
    match (view.unresolved_expansion_count, withheld) {
        (Some(count), _) => merged.unresolved_expansions.value(ordinal, count),
        (None, Some(reason)) => merged.unresolved_expansions.unavailable(ordinal, reason),
        (None, None) => return Err(unobserved("E")),
    }
    Ok(())
}

fn observe_only(records: &mut Vec<OnlyUse>, ordinal: usize, function: &OnlyView) {
    let key = match function.braces {
        Some(braces) => OnlyKey::Written(braces),
        None => OnlyKey::Generated {
            start: function.source_range.start,
            name: function.definitions[0].name.clone(),
        },
    };
    let record = match records.iter().position(|record| record.key == key) {
        Some(index) => &mut records[index],
        None => {
            records.push(OnlyUse {
                key,
                name: function.definitions[0].name.clone(),
                source_range: function.source_range,
                effective: Agreement::default(),
                internal: Agreement::default(),
                interrupt: Agreement::default(),
                names: Vec::new(),
                points: Points::default(),
                compiled: Vec::new(),
                fingerprints: CompiledUse::default(),
            });
            records.last_mut().expect("pushed above")
        }
    };
    record.effective.observe(ordinal, &function.effective);
    record
        .internal
        .observe_definitions(ordinal, &function.definitions, |one| &one.internal_linkage);
    record
        .interrupt
        .observe_definitions(ordinal, &function.definitions, |one| &one.interrupt);
    remember(&mut record.names, &function.definitions);
    if !skipped(&function.effective) {
        record.compiled.push(unit_number(ordinal));
    }
    record.points.observe(&function.macro_points);
    record
        .fingerprints
        .observe(ordinal, &function.effective, &function.compiled);
}

/// The profile number as the work tables key it.
fn number(profile: usize) -> u32 {
    u32::try_from(profile).expect("fewer than 2^32 profiles")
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

fn remember(names: &mut Vec<String>, definitions: &[ClangDefinition]) {
    for definition in definitions {
        if !names.contains(&definition.name) {
            names.push(definition.name.clone());
        }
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
