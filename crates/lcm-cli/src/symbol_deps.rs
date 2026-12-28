//! ADR-055: each file's references to file-scope functions and variables, per
//! profile, and `EXTERNAL_SYMBOL_COUNT`, `DATA_COUPLING` and
//! `CONTROL_COUPLING` computed from them. A reference without a definition in
//! its unit is bound by name to the profile's definitions, known only once
//! every unit has been analyzed, so the values and the stored `address`/`data`
//! references are written then.

use std::collections::BTreeSet;

use lcm_core::{
    Availability, EntityKind, MetricValue, Scope, SymbolKind, SymbolReferenceRecord,
    SymbolTargetKind, SymbolUsage, UnavailableReason,
};
use lcm_cpp_bridge::{
    EffectiveOnlyFunction, ProfileResult, SourceEffect, SymbolReference, SymbolUse,
    VariableDefinition,
};
use lcm_storage::{Scratch, SymbolFound, SymbolRef, SymbolView};
use sha2::{Digest, Sha256};

use crate::analyze::{AnalyzeError, build_metric, function_count_e};
use crate::source_metrics::Reading;

/// Where a unit says a reference's definition is.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum UnitTarget {
    /// An analyzed file of the unit, by ledger number.
    File(u32),
    /// Not in the unit's analyzed files: the profile decides by name.
    Name,
}

/// One reference as a unit reports it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct UnitReference {
    name: String,
    symbol: SymbolKind,
    usage: SymbolUse,
    external: bool,
    target: UnitTarget,
}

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
    symbol: SymbolKind,
    usage: SymbolUse,
    external: bool,
    target: Target,
}

/// The references of one unit's view of one file, and the definitions it
/// compiled, as the work tables keep them (ADR-072).
struct View {
    /// `None` when an error withheld the unit's E.
    references: Option<Vec<UnitReference>>,
    /// The names of the file's definitions with external linkage that the
    /// unit compiled: functions with an E function, variables (a tentative
    /// definition included).
    definitions: Vec<(SymbolKind, String)>,
}

/// The decisions about the references the units of each profile observed in
/// the analyzed files; the observations are in the work tables.
pub(crate) struct SymbolLedger {
    profiles: Vec<String>,
}

/// The values and the `address`/`data` references of one stored file.
pub(crate) struct FileSymbolValues {
    pub(crate) ordinal: usize,
    pub(crate) path: String,
    pub(crate) values: Vec<MetricValue>,
    pub(crate) references: Vec<SymbolReferenceRecord>,
}

const METRICS: [&str; 3] = ["EXTERNAL_SYMBOL_COUNT", "DATA_COUPLING", "CONTROL_COUPLING"];

/// The external-linkage definitions of one analyzed file in a unit's result.
fn definitions(
    functions: &[SourceEffect],
    effective_only: &[EffectiveOnlyFunction],
    variables: Option<&Vec<VariableDefinition>>,
) -> Vec<(SymbolKind, String)> {
    let functions = functions
        .iter()
        .filter(|function| function.calls.is_some() && !function.internal_linkage)
        .filter_map(|function| function.name.clone());
    let only = effective_only
        .iter()
        .filter(|function| !function.internal_linkage)
        .map(|function| function.name.clone());
    functions
        .chain(only)
        .map(|name| (SymbolKind::Function, name))
        .chain(
            variables
                .into_iter()
                .flatten()
                .map(|variable| (SymbolKind::Variable, variable.name.clone())),
        )
        .collect()
}

impl SymbolLedger {
    pub(crate) fn new(profiles: Vec<String>) -> Self {
        Self { profiles }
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
        let unit_files = std::iter::once((
            &result.functions,
            &result.effective_only,
            result.variable_definitions.as_ref(),
            result.symbol_references.as_ref(),
        ))
        .chain(result.headers.iter().map(|header| {
            (
                &header.functions,
                &header.effective_only,
                header.variable_definitions.as_ref(),
                header.symbol_references.as_ref(),
            )
        }));
        let profile = u32::try_from(profile).expect("fewer than 2^32 profiles");
        let mut count = 0;
        for (at, (functions, effective_only, variables, references)) in unit_files.enumerate() {
            count += 1;
            // The references of an excluded file are not recorded.
            let Some(Some(file)) = files.get(at).copied() else {
                continue;
            };
            let references = references
                .map(|references| {
                    references
                        .iter()
                        .map(|reference| unit_reference(reference, files))
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()?;
            let view = View {
                references,
                definitions: definitions(functions, effective_only, variables),
            };
            let hash = view_hash(&view);
            scratch.symbol_observe(profile, file, at == 0, &hash, || stored_view(view))?;
        }
        if count != files.len() {
            return Err(AnalyzeError::Analysis(
                "the unit's files and its results differ in number".into(),
            ));
        }
        Ok(())
    }

    /// The file numbered `file` is stored with `values`.
    pub(crate) fn stored(
        &mut self,
        scratch: &Scratch,
        file: u32,
        values: &[MetricValue],
    ) -> Result<(), AnalyzeError> {
        if self.profiles.is_empty() {
            return Ok(());
        }
        // `FUNCTION_COUNT` in E by profile number.
        let counted: Vec<Option<(Availability, Option<UnavailableReason>)>> = self
            .profiles
            .iter()
            .map(|profile| function_count_e(values, profile))
            .collect();
        let counted =
            serde_json::to_vec(&counted).map_err(|err| AnalyzeError::Analysis(err.to_string()))?;
        scratch.symbol_store(file, &counted)?;
        Ok(())
    }

    /// Hand the values and references of every stored file to `emit`, file by
    /// file, each as it is built (the values of all the files are never held
    /// at once). `emit` gives `false` to stop; this gives whether every file
    /// was handed over.
    pub(crate) fn into_values(
        self,
        scratch: &Scratch,
        emit: &mut dyn FnMut(FileSymbolValues) -> bool,
    ) -> Result<bool, AnalyzeError> {
        scratch.symbol_define()?;
        let path_of = |file: u32| Ok::<_, AnalyzeError>(scratch.path(file)?);
        for file in scratch.symbol_stored()? {
            let (ordinal, path) = scratch.stored_file(file)?;
            let counted: Vec<Option<(Availability, Option<UnavailableReason>)>> =
                serde_json::from_slice(&scratch.symbol_counted(file)?)
                    .map_err(|err| AnalyzeError::Analysis(err.to_string()))?;
            let mut values = Vec::new();
            let mut references = Vec::new();
            for (number, profile) in self.profiles.iter().enumerate() {
                let Some(counted) = counted[number] else {
                    continue;
                };
                let profile_number = u32::try_from(number).expect("fewer than 2^32 profiles");
                let readings = match counted {
                    (Availability::Available, _) => {
                        let mut sets = scratch
                            .symbol_decided(profile_number, file)?
                            .into_iter()
                            .map(|view| {
                                let found = scratch
                                    .symbol_found(profile_number, view)?
                                    .ok_or_else(|| {
                                        AnalyzeError::Analysis(format!(
                                            "{path}: a unit withheld the references of a counted file"
                                        ))
                                    })?;
                                Ok::<_, AnalyzeError>(
                                    found.into_iter().map(resolve).collect::<BTreeSet<_>>(),
                                )
                            });
                        let first = sets.next().ok_or_else(|| {
                            AnalyzeError::Analysis(format!(
                                "{path}: FUNCTION_COUNT is known without a unit"
                            ))
                        })??;
                        let mut dependent = false;
                        for set in sets {
                            dependent |= set? != first;
                        }
                        if dependent {
                            let unknown =
                                || Reading::unknown(UnavailableReason::TranslationUnitDependent);
                            [unknown(), unknown(), unknown()]
                        } else {
                            for reference in &first {
                                if let Some(record) = record(reference, profile, &path_of)? {
                                    references.push(record);
                                }
                            }
                            counts(&first, file)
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
            references.sort_by(|a, b| {
                (
                    &a.build_profile_id,
                    &a.name,
                    a.symbol_kind,
                    a.usage,
                    a.target_kind,
                    &a.target,
                )
                    .cmp(&(
                        &b.build_profile_id,
                        &b.name,
                        b.symbol_kind,
                        b.usage,
                        b.target_kind,
                        &b.target,
                    ))
            });
            if !emit(FileSymbolValues {
                ordinal,
                path,
                values,
                references,
            }) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// The codes the work tables keep of a symbol kind and a use.
fn symbol_code(symbol: SymbolKind) -> u8 {
    match symbol {
        SymbolKind::Function => 0,
        SymbolKind::Variable => 1,
    }
}

fn symbol_from_code(code: u8) -> SymbolKind {
    match code {
        0 => SymbolKind::Function,
        _ => SymbolKind::Variable,
    }
}

fn usage_code(usage: SymbolUse) -> u8 {
    match usage {
        SymbolUse::Call => 0,
        SymbolUse::Address => 1,
        SymbolUse::Data => 2,
    }
}

fn usage_from_code(code: u8) -> SymbolUse {
    match code {
        0 => SymbolUse::Call,
        1 => SymbolUse::Address,
        _ => SymbolUse::Data,
    }
}

/// A view in the form the work tables keep.
fn stored_view(view: View) -> SymbolView {
    SymbolView {
        references: view.references.map(|references| {
            references
                .into_iter()
                .map(|reference| SymbolRef {
                    name: reference.name,
                    symbol: symbol_code(reference.symbol),
                    usage: usage_code(reference.usage),
                    external: reference.external,
                    target: match reference.target {
                        UnitTarget::File(file) => Some(file),
                        UnitTarget::Name => None,
                    },
                })
                .collect()
        }),
        definitions: view
            .definitions
            .into_iter()
            .map(|(symbol, name)| (symbol_code(symbol), name))
            .collect(),
    }
}

/// The SHA-256 that tells two views apart.
fn view_hash(view: &View) -> [u8; 32] {
    let mut hash = Sha256::new();
    let text = |hash: &mut Sha256, text: &str| {
        hash.update((text.len() as u64).to_le_bytes());
        hash.update(text.as_bytes());
    };
    match &view.references {
        None => hash.update([0]),
        Some(references) => {
            hash.update([1]);
            hash.update((references.len() as u64).to_le_bytes());
            for reference in references {
                text(&mut hash, &reference.name);
                hash.update([
                    symbol_code(reference.symbol),
                    usage_code(reference.usage),
                    u8::from(reference.external),
                ]);
                match reference.target {
                    UnitTarget::File(file) => {
                        hash.update([0]);
                        hash.update(file.to_le_bytes());
                    }
                    UnitTarget::Name => hash.update([1]),
                }
            }
        }
    }
    hash.update((view.definitions.len() as u64).to_le_bytes());
    for (symbol, name) in &view.definitions {
        hash.update([symbol_code(*symbol)]);
        text(&mut hash, name);
    }
    hash.finalize().into()
}

fn unit_reference(
    reference: &SymbolReference,
    files: &[Option<u32>],
) -> Result<UnitReference, AnalyzeError> {
    let target = match reference.definition {
        Some(at) => {
            let file = files.get(at as usize).ok_or_else(|| {
                AnalyzeError::Analysis("a reference names no analyzed file".into())
            })?;
            // A definition in an excluded file is not an analyzed one.
            file.map_or(UnitTarget::Name, UnitTarget::File)
        }
        None => UnitTarget::Name,
    };
    Ok(UnitReference {
        name: reference.name.clone(),
        symbol: match reference.symbol {
            lcm_cpp_bridge::SymbolKind::Function => SymbolKind::Function,
            lcm_cpp_bridge::SymbolKind::Variable => SymbolKind::Variable,
        },
        usage: reference.usage,
        external: reference.external_linkage,
        target,
    })
}

/// ADR-055 (ADR-046 supplement): the unit's own definition, else the profile's
/// external-linkage definitions of the same kind and name (`defined` of them).
fn resolve(found: SymbolFound) -> Resolved {
    let reference = found.reference;
    let target = match (reference.target, reference.external) {
        (Some(file), _) => Target::File(file),
        (None, true) => match (found.defined, found.first) {
            (1, Some(file)) => Target::File(file),
            (defined, _) if defined >= 2 => Target::Ambiguous,
            _ => Target::External,
        },
        (None, false) => Target::External,
    };
    Resolved {
        name: reference.name,
        symbol: symbol_from_code(reference.symbol),
        usage: usage_from_code(reference.usage),
        external: reference.external,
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
    let coupled = |usage: SymbolUse| -> BTreeSet<u32> {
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
        Reading::available((coupled(SymbolUse::Data).len() as i64).into()),
        Reading::available((coupled(SymbolUse::Address).len() as i64).into()),
    ]
}

/// The stored form of an `address` or `data` reference; a `call` is an
/// ADR-046 edge and is not stored again.
fn record(
    reference: &Resolved,
    profile: &str,
    path_of: &dyn Fn(u32) -> Result<String, AnalyzeError>,
) -> Result<Option<SymbolReferenceRecord>, AnalyzeError> {
    let usage = match reference.usage {
        SymbolUse::Call => return Ok(None),
        SymbolUse::Address => SymbolUsage::Address,
        SymbolUse::Data => SymbolUsage::Data,
    };
    let (target_kind, target) = match reference.target {
        Target::File(file) => (SymbolTargetKind::File, Some(path_of(file)?)),
        Target::External => (SymbolTargetKind::External, None),
        Target::Ambiguous => (SymbolTargetKind::Ambiguous, None),
    };
    Ok(Some(SymbolReferenceRecord {
        build_profile_id: profile.to_owned(),
        name: reference.name.clone(),
        symbol_kind: reference.symbol,
        usage,
        target_kind,
        target,
    }))
}
