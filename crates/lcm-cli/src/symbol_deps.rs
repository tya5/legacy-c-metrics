//! ADR-055, ADR-085: each file's references to functions and file-scope
//! variables, per profile, and what is computed from them:
//! `EXTERNAL_SYMBOL_COUNT`, `DATA_COUPLING` and `CONTROL_COUPLING` of a file,
//! `VARIABLE_*` of a variable. A reference without a definition in its unit is
//! bound by name to the profile's definitions, known only once every unit has
//! been analyzed, so the values and the stored references are written then.

use std::collections::BTreeSet;

use lcm_core::{
    Availability, EntityKind, MetricValue, Scope, SymbolReferenceRecord, SymbolTargetKind,
    UnavailableReason, VariableDeclaration, VariablePosition, VariableReferenceRecord,
    VariableSnapshot, VariableUsage,
};
use lcm_cpp_bridge::{
    EffectiveOnlyFunction, ProfileResult, ProfileStatus, SourceEffect, SymbolUse,
    VariableDefinition, VariableReference,
};
use lcm_storage::{
    FUNCTION, Scratch, SymbolFound, SymbolRef, SymbolRefs, SymbolView, UsePosition, VARIABLE,
    VariableRef, VariableTarget,
};
use sha2::{Digest, Sha256};

use crate::analyze::{AnalyzeError, build_metric, function_counts, json_id};
use crate::call_graph::{FunctionKey, only_key};
use crate::source_metrics::Reading;
use crate::unseen::UnseenReads;
use crate::variables::VariableState;

/// Where a reference's definition is in the profile.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Target {
    File(u32),
    External,
    Ambiguous,
}

/// One reference with its definition decided.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Resolved {
    name: String,
    /// `None`: of a variable.
    usage: Option<SymbolUse>,
    external: bool,
    target: Target,
}

/// The decisions about the references the units of each profile observed in
/// the analyzed files; the observations are in the work tables.
pub(crate) struct SymbolLedger {
    profiles: Vec<String>,
    /// By profile: a unit of the profile is `partial`.
    partial: Vec<bool>,
}

/// The values and the references of one stored file.
pub(crate) struct FileSymbolValues {
    pub(crate) ordinal: usize,
    pub(crate) path: String,
    pub(crate) values: Vec<MetricValue>,
    pub(crate) references: Vec<SymbolReferenceRecord>,
    pub(crate) variable_references: Vec<VariableReferenceRecord>,
    pub(crate) variable_declarations: Vec<VariableDeclaration>,
    /// The values of the variables defined in the file, by position in it.
    pub(crate) variables: Vec<(usize, Vec<MetricValue>)>,
}

const METRICS: [&str; 3] = ["EXTERNAL_SYMBOL_COUNT", "DATA_COUPLING", "CONTROL_COUPLING"];

pub(crate) const VARIABLE_METRICS: [&str; 3] = [
    "VARIABLE_FUNCTION_COUNT",
    "VARIABLE_FILE_COUNT",
    "VARIABLE_WRITER_FILE_COUNT",
];

/// The external-linkage definitions of one analyzed file in a unit's result.
fn definitions(
    functions: &[SourceEffect],
    effective_only: &[EffectiveOnlyFunction],
    variables: Option<&Vec<VariableDefinition>>,
) -> Vec<(u8, String)> {
    // ADR-083: a function a unit reads several times defines each of its names.
    let names: BTreeSet<&str> = functions
        .iter()
        .flat_map(|function| &function.definitions)
        .chain(
            effective_only
                .iter()
                .flat_map(|function| &function.definitions),
        )
        .filter(|one| !one.internal_linkage)
        .map(|one| one.name.as_str())
        .collect();
    names
        .into_iter()
        .map(|name| (FUNCTION, name.to_owned()))
        .chain(
            variables
                .into_iter()
                .flatten()
                .filter(|variable| !variable.internal_linkage)
                .map(|variable| (VARIABLE, variable.name.clone())),
        )
        .collect()
}

impl SymbolLedger {
    pub(crate) fn new(profiles: Vec<String>) -> Self {
        let partial = vec![false; profiles.len()];
        Self { profiles, partial }
    }

    /// A unit of profile number `profile` could not be analyzed at all
    /// (ADR-091): it may use any variable with external linkage.
    pub(crate) fn lost_unit(&mut self, profile: usize) {
        self.partial[profile] = true;
    }

    /// The references one unit of profile number `profile` observed. `files`
    /// are its analyzed files as ledger numbers (its own file, then its
    /// headers; `None`: excluded, ADR-023).
    pub(crate) fn observe_unit(
        &mut self,
        scratch: &Scratch,
        profile: usize,
        files: &[Option<u32>],
        result: &ProfileResult,
    ) -> Result<(), AnalyzeError> {
        self.partial[profile] |= result.status == ProfileStatus::Partial;
        let unit_files = std::iter::once((
            &result.functions,
            &result.effective_only,
            result.variable_definitions.as_ref(),
            result.symbol_references.as_ref(),
            result.initializer_references.as_ref(),
            result.variable_declarations.as_ref(),
        ))
        .chain(result.headers.iter().map(|header| {
            (
                &header.functions,
                &header.effective_only,
                header.variable_definitions.as_ref(),
                header.symbol_references.as_ref(),
                header.initializer_references.as_ref(),
                header.variable_declarations.as_ref(),
            )
        }));
        let profile = u32::try_from(profile).expect("fewer than 2^32 profiles");
        let mut count = 0;
        // ADR-109: the first place in an analyzed file; the macro is written at
        // the first place of all.
        let position = |one: &lcm_cpp_bridge::VariablePosition| {
            one.at.iter().enumerate().find_map(|(step, &[at, line])| {
                Some(UsePosition {
                    file: files[at as usize]?,
                    line,
                    macro_name: one.macro_name.clone().filter(|_| step == 0),
                })
            })
        };
        // The file a unit names, by ledger number; none in an excluded file,
        // which is not an analyzed one.
        let target = |definition: Option<u32>| definition.and_then(|at| files[at as usize]);
        for (at, (functions, effective_only, variables, references, initializers, declarations)) in
            unit_files.enumerate()
        {
            count += 1;
            // The references of an excluded file are not recorded.
            let Some(Some(file)) = files.get(at).copied() else {
                continue;
            };
            let references = references
                .zip(initializers)
                .map(|(references, initializers)| {
                    let uses = |key: Vec<u8>, variables: &[VariableReference]| {
                        variables
                            .iter()
                            .map(|one| {
                                let symbol = SymbolRef {
                                    name: one.name.clone(),
                                    usage: usage_code(one.usage),
                                    external: one.external_linkage,
                                    target: target(one.definition),
                                };
                                VariableRef {
                                    key: key.clone(),
                                    symbol,
                                    positions: one.positions.iter().filter_map(position).collect(),
                                }
                            })
                            .collect::<Vec<_>>()
                    };
                    let mut variables = uses(Vec::new(), initializers);
                    for (index, function) in functions.iter().enumerate() {
                        let index = u32::try_from(index).expect("fewer than 2^32 functions");
                        let key = FunctionKey::Source(index).encode();
                        variables.extend(uses(key, &function.variable_references));
                    }
                    for (index, function) in effective_only.iter().enumerate() {
                        let key = only_key(function, index, at == 0).encode();
                        variables.extend(uses(key, &function.variable_references));
                    }
                    SymbolRefs {
                        functions: references
                            .iter()
                            .map(|one| SymbolRef {
                                name: one.name.clone(),
                                usage: use_code(one.usage),
                                external: one.external_linkage,
                                target: target(one.definition),
                            })
                            .collect(),
                        variables,
                    }
                });
            let view = SymbolView {
                references,
                definitions: definitions(functions, effective_only, variables),
                declarations: declarations
                    .into_iter()
                    .flatten()
                    .map(|one| (one.name.clone(), target(one.definition)))
                    .collect(),
            };
            let hash = view_hash(&view);
            scratch.symbol_observe(profile, file, at == 0, &hash, || view)?;
        }
        if count != files.len() {
            return Err(AnalyzeError::Analysis(
                "the unit's files and its results differ in number".into(),
            ));
        }
        Ok(())
    }

    /// The file numbered `file` is stored with `variables`, whose states by
    /// profile are `states`.
    pub(crate) fn stored(
        &self,
        scratch: &Scratch,
        file: u32,
        variables: &[VariableSnapshot],
        states: &[Vec<VariableState>],
    ) -> Result<(), AnalyzeError> {
        for (position, (variable, states)) in variables.iter().zip(states).enumerate() {
            let states = serde_json::to_vec(states)
                .map_err(|err| AnalyzeError::Analysis(err.to_string()))?;
            scratch.store_variable(file, position, &variable.name, &states)?;
        }
        Ok(())
    }

    /// Hand the values and references of every stored file to `emit`, file by
    /// file, each as it is built (the values of all the files are never held
    /// at once). `emit` gives `false` to stop; this gives whether every file
    /// was handed over.
    pub(crate) fn into_values(
        self,
        scratch: &Scratch,
        unseen: &UnseenReads,
        emit: &mut dyn FnMut(FileSymbolValues) -> bool,
    ) -> Result<bool, AnalyzeError> {
        scratch.symbol_define()?;
        let path_of = |file: u32| Ok::<_, AnalyzeError>(scratch.path(file)?);
        for file in scratch.function_count_files()? {
            let (ordinal, path) = scratch.stored_file(file)?;
            let counted = function_counts(scratch, file)?;
            let mut values = Vec::new();
            let mut references = Vec::new();
            let mut variable_references = Vec::new();
            let mut variable_declarations = Vec::new();
            for (number, profile) in self.profiles.iter().enumerate() {
                let profile_number = u32::try_from(number).expect("fewer than 2^32 profiles");
                // The references of each view that decides the file; none where
                // an error withheld the unit's E.
                let sets = scratch
                    .symbol_decided(profile_number, file)?
                    .into_iter()
                    .map(|view| {
                        Ok(scratch
                            .symbol_found(profile_number, view)?
                            .map(|found| found.into_iter().map(resolve).collect()))
                    })
                    .collect::<Result<Vec<Option<BTreeSet<Resolved>>>, AnalyzeError>>()?;
                // ADR-085: what any unit found is recorded, whatever the
                // availability of the counts.
                let found: BTreeSet<&Resolved> = sets.iter().flatten().flatten().collect();
                for reference in found {
                    references.extend(record(reference, profile, &path_of)?);
                }
                uses(
                    scratch,
                    (profile_number, profile),
                    (file, &path),
                    &path_of,
                    &mut variable_references,
                )?;
                for (name, target) in scratch.variable_declarations(profile_number, file)? {
                    let (target_kind, target) = place(target, &path_of)?;
                    variable_declarations.push(VariableDeclaration {
                        build_profile_id: profile.clone(),
                        name,
                        target_kind,
                        target,
                    });
                }
                let Some(counted) = counted[number] else {
                    continue;
                };
                let readings = match counted {
                    (Availability::Available, _) => {
                        let sets = sets.into_iter().collect::<Option<Vec<_>>>().ok_or_else(
                            || {
                                AnalyzeError::Analysis(format!(
                                    "{path}: a counted file has no references in the work tables"
                                ))
                            },
                        )?;
                        let (first, others) = sets.split_first().ok_or_else(|| {
                            AnalyzeError::Analysis(format!(
                                "{path}: FUNCTION_COUNT is known without a unit"
                            ))
                        })?;
                        if others.iter().any(|set| set != first) {
                            let unknown =
                                || Reading::unknown(UnavailableReason::TranslationUnitDependent);
                            [unknown(), unknown(), unknown()]
                        } else {
                            counts(first, file)
                        }
                    }
                    (availability, reason) => {
                        let reason = reason.expect("an unavailable value has a reason");
                        let unavailable = || Reading::unavailable(availability, reason);
                        [unavailable(), unavailable(), unavailable()]
                    }
                };
                for (metric, reading) in METRICS.into_iter().zip(readings) {
                    values.push(build_metric(
                        metric,
                        Scope::I,
                        EntityKind::File,
                        &path,
                        Some(profile),
                        reading,
                    )?);
                }
            }
            let variables = self.variable_values(scratch, unseen, file, &path)?;
            if !emit(FileSymbolValues {
                ordinal,
                path,
                values,
                references,
                variable_references,
                variable_declarations,
                variables,
            }) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

impl SymbolLedger {
    /// ADR-085: the values of the variables defined in the stored file `file`.
    fn variable_values(
        &self,
        scratch: &Scratch,
        unseen: &UnseenReads,
        file: u32,
        path: &str,
    ) -> Result<Vec<(usize, Vec<MetricValue>)>, AnalyzeError> {
        let mut variables = Vec::new();
        for variable in scratch.stored_variables(file)? {
            let states: Vec<VariableState> = serde_json::from_slice(&variable.state)
                .map_err(|err| AnalyzeError::Analysis(err.to_string()))?;
            let id = json_id(&(path, &variable.name))?;
            let mut values = Vec::new();
            for (number, (profile, state)) in self.profiles.iter().zip(states).enumerate() {
                let readings =
                    self.variable_readings(scratch, unseen, number, file, &variable.name, state)?;
                for (metric, reading) in VARIABLE_METRICS.into_iter().zip(readings) {
                    values.push(build_metric(
                        metric,
                        Scope::I,
                        EntityKind::Variable,
                        &id,
                        Some(profile),
                        reading,
                    )?);
                }
            }
            variables.push((variable.position, values));
        }
        Ok(variables)
    }

    /// The values of the variable `name` of the file `file` in profile number
    /// `number`, as [`VARIABLE_METRICS`].
    fn variable_readings(
        &self,
        scratch: &Scratch,
        unseen: &UnseenReads,
        number: usize,
        file: u32,
        name: &str,
        state: VariableState,
    ) -> Result<[Reading; 3], AnalyzeError> {
        let profile = u32::try_from(number).expect("fewer than 2^32 profiles");
        let unknown = |reason| {
            let unknown = || Reading::unknown(reason);
            Ok([unknown(), unknown(), unknown()])
        };
        let internal = match state {
            VariableState::Undefined(availability, reason) => {
                let unavailable = || Reading::unavailable(availability, reason);
                return Ok([unavailable(), unavailable(), unavailable()]);
            }
            VariableState::Defined { internal: None } => {
                return unknown(UnavailableReason::TranslationUnitDependent);
            }
            VariableState::Defined {
                internal: Some(internal),
            } => internal,
        };
        // An `ambiguous` use is of a name with external linkage.
        if !internal && scratch.variable_ambiguous(profile, name)? {
            return unknown(UnavailableReason::AmbiguousDefinition);
        }
        // Only a unit that reads the definition can use an internal one.
        let incomplete = if internal {
            // ADR-093: or a unit that did not record the file it reads.
            scratch.file_read_partially(profile, file)? || unseen.of(number, file).is_some()
        } else {
            self.partial[number]
        };
        if incomplete {
            return unknown(UnavailableReason::IncompleteSymbolReferences);
        }
        let uses = scratch.uses_of_variable(profile, file, name)?;
        let functions: BTreeSet<_> = uses
            .iter()
            .filter(|(_, key, _)| !key.is_empty())
            .map(|(file, key, _)| (file, key))
            .collect();
        let files: BTreeSet<u32> = uses.iter().map(|(file, ..)| *file).collect();
        let writers: BTreeSet<u32> = uses
            .iter()
            .filter(|(.., usage)| USAGES[usize::from(*usage)].writes())
            .map(|(file, ..)| *file)
            .collect();
        Ok([functions.len(), files.len(), writers.len()]
            .map(|count| Reading::available((count as i64).into())))
    }
}

/// The codes the work tables keep of a use of a function.
fn use_code(usage: SymbolUse) -> u8 {
    match usage {
        SymbolUse::Call => 0,
        SymbolUse::Address => 1,
    }
}

const USAGES: [VariableUsage; 5] = [
    VariableUsage::Read,
    VariableUsage::Write,
    VariableUsage::ReadWrite,
    VariableUsage::AddressConst,
    VariableUsage::Address,
];

/// The code the work tables keep of a use of a variable: its place in
/// [`USAGES`].
fn usage_code(usage: VariableUsage) -> u8 {
    match usage {
        VariableUsage::Read => 0,
        VariableUsage::Write => 1,
        VariableUsage::ReadWrite => 2,
        VariableUsage::AddressConst => 3,
        VariableUsage::Address => 4,
    }
}

/// The SHA-256 that tells two views apart.
fn view_hash(view: &SymbolView) -> [u8; 32] {
    let mut hash = Sha256::new();
    let bytes = |hash: &mut Sha256, bytes: &[u8]| {
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    };
    let reference = |hash: &mut Sha256, one: &SymbolRef| {
        bytes(hash, one.name.as_bytes());
        hash.update([
            one.usage,
            u8::from(one.external),
            u8::from(one.target.is_some()),
        ]);
        hash.update(one.target.unwrap_or(0).to_le_bytes());
    };
    match &view.references {
        None => hash.update([0]),
        Some(references) => {
            hash.update([1]);
            hash.update((references.functions.len() as u64).to_le_bytes());
            for one in &references.functions {
                reference(&mut hash, one);
            }
            hash.update((references.variables.len() as u64).to_le_bytes());
            for one in &references.variables {
                bytes(&mut hash, &one.key);
                reference(&mut hash, &one.symbol);
                hash.update((one.positions.len() as u64).to_le_bytes());
                for at in &one.positions {
                    hash.update(at.file.to_le_bytes());
                    hash.update(at.line.to_le_bytes());
                    hash.update([u8::from(at.macro_name.is_some())]);
                    bytes(&mut hash, at.macro_name.as_deref().unwrap_or("").as_bytes());
                }
            }
        }
    }
    hash.update((view.definitions.len() as u64).to_le_bytes());
    for (symbol, name) in &view.definitions {
        hash.update([*symbol]);
        bytes(&mut hash, name.as_bytes());
    }
    hash.update((view.declarations.len() as u64).to_le_bytes());
    for (name, target) in &view.declarations {
        bytes(&mut hash, name.as_bytes());
        hash.update([u8::from(target.is_some())]);
        hash.update(target.unwrap_or(0).to_le_bytes());
    }
    hash.finalize().into()
}

/// ADR-055 (ADR-046 supplement): the unit's own definition, else the profile's
/// external-linkage definitions of the same kind and name (`defined` of them).
fn resolve(found: SymbolFound) -> Resolved {
    let target = match (found.target, found.external) {
        (Some(file), _) => Target::File(file),
        (None, true) => match (found.defined, found.first) {
            (1, Some(file)) => Target::File(file),
            (defined, _) if defined >= 2 => Target::Ambiguous,
            _ => Target::External,
        },
        (None, false) => Target::External,
    };
    Resolved {
        name: found.name,
        usage: found.usage.map(|code| match code {
            0 => SymbolUse::Call,
            _ => SymbolUse::Address,
        }),
        external: found.external,
        target,
    }
}

/// `EXTERNAL_SYMBOL_COUNT`, `DATA_COUPLING`, `CONTROL_COUPLING` of the file
/// numbered `file`.
fn counts(references: &BTreeSet<Resolved>, file: u32) -> [Reading; 3] {
    let external: BTreeSet<&str> = references
        .iter()
        .filter(|reference| reference.external && reference.target != Target::File(file))
        .map(|reference| reference.name.as_str())
        .collect();
    let coupled = |usage: Option<SymbolUse>| -> BTreeSet<u32> {
        references
            .iter()
            .filter(|reference| reference.usage == usage)
            .filter_map(|reference| match reference.target {
                Target::File(target) if target != file => Some(target),
                _ => None,
            })
            .collect()
    };
    [
        Reading::available((external.len() as i64).into()),
        Reading::available((coupled(None).len() as i64).into()),
        Reading::available((coupled(Some(SymbolUse::Address)).len() as i64).into()),
    ]
}

/// The stored form of a function's use as a value; a `call` is an ADR-046
/// edge, and the uses of variables are stored apart (ADR-085).
fn record(
    reference: &Resolved,
    profile: &str,
    path_of: &dyn Fn(u32) -> Result<String, AnalyzeError>,
) -> Result<Option<SymbolReferenceRecord>, AnalyzeError> {
    if reference.usage != Some(SymbolUse::Address) {
        return Ok(None);
    }
    let (target_kind, target) = match reference.target {
        Target::File(file) => (SymbolTargetKind::File, Some(path_of(file)?)),
        Target::External => (SymbolTargetKind::External, None),
        Target::Ambiguous => (SymbolTargetKind::Ambiguous, None),
    };
    Ok(Some(SymbolReferenceRecord {
        build_profile_id: profile.to_owned(),
        name: reference.name.clone(),
        target_kind,
        target,
    }))
}

/// The stored form of where a variable's definition is.
fn place(
    target: VariableTarget,
    path_of: &dyn Fn(u32) -> Result<String, AnalyzeError>,
) -> Result<(SymbolTargetKind, Option<String>), AnalyzeError> {
    Ok(match target {
        VariableTarget::File(file) => (SymbolTargetKind::File, Some(path_of(file)?)),
        VariableTarget::External => (SymbolTargetKind::External, None),
        VariableTarget::Ambiguous => (SymbolTargetKind::Ambiguous, None),
    })
}

/// ADR-085: add to `records` the uses of variables written in a file (its
/// number and path) in a profile (its number and ID).
fn uses(
    scratch: &Scratch,
    (number, profile): (u32, &str),
    (file, path): (u32, &str),
    path_of: &dyn Fn(u32) -> Result<String, AnalyzeError>,
    records: &mut Vec<VariableReferenceRecord>,
) -> Result<(), AnalyzeError> {
    // The uses of one function are next to each other.
    let mut last: Option<(Vec<u8>, Option<String>)> = None;
    for one in scratch.variable_uses(number, file)? {
        if last.as_ref().is_none_or(|(key, _)| *key != one.key) {
            let id = if one.key.is_empty() {
                None
            } else {
                let id = scratch
                    .stored_built_id(number as usize, file, &one.key)?
                    .ok_or_else(|| {
                        AnalyzeError::Analysis(format!(
                            "{path}: a function that uses {} was not stored",
                            one.name
                        ))
                    })?;
                Some(id)
            };
            last = Some((one.key, id));
        }
        let (target_kind, target) = place(one.target, path_of)?;
        let mut positions = one
            .positions
            .into_iter()
            .map(|at| {
                Ok(VariablePosition {
                    path: path_of(at.file)?,
                    line: at.line,
                    macro_name: at.macro_name,
                })
            })
            .collect::<Result<Vec<_>, AnalyzeError>>()?;
        positions.sort_unstable();
        records.push(VariableReferenceRecord {
            build_profile_id: profile.to_owned(),
            function_id: last.as_ref().and_then(|(_, id)| id.clone()),
            name: one.name,
            target_kind,
            target,
            usage: USAGES[usize::from(one.usage)],
            positions,
        });
    }
    Ok(())
}
