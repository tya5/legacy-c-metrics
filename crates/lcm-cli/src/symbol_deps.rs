//! ADR-055: each file's references to file-scope functions and variables, per
//! profile, and `EXTERNAL_SYMBOL_COUNT`, `DATA_COUPLING` and
//! `CONTROL_COUPLING` computed from them. A reference without a definition in
//! its unit is bound by name to the profile's definitions, known only once
//! every unit has been analyzed, so the values and the stored `address`/`data`
//! references are written then.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use lcm_core::{
    Availability, EntityKind, MetricValue, Scope, SymbolKind, SymbolReferenceRecord,
    SymbolTargetKind, SymbolUsage, UnavailableReason,
};
use lcm_cpp_bridge::{
    EffectiveOnlyFunction, ProfileResult, SourceEffect, SymbolReference, SymbolUse,
    VariableDefinition,
};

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

/// What one unit observed of one file.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct View {
    /// `None` when an error withheld the unit's E.
    references: Option<Vec<UnitReference>>,
    /// The names of the file's definitions with external linkage that the
    /// unit compiled: functions with an E function, variables (a tentative
    /// definition included).
    definitions: Vec<(SymbolKind, String)>,
}

/// One file in one profile: as its own unit observed it, and as the units
/// that read it as a header did (ADR-024). The units that saw the same are
/// one view: what is decided from the views (the definitions found, whether
/// the units agree on the references) is the same for a view seen once or by
/// every unit, so the ledger holds each distinct view once, not one per unit.
#[derive(Default)]
struct FileViews {
    own: Option<View>,
    read: BTreeSet<View>,
}

impl FileViews {
    fn decided(&self) -> impl Iterator<Item = &View> {
        let read = self.own.is_none().then_some(&self.read);
        self.own.iter().chain(read.into_iter().flatten())
    }
}

/// A stored file.
struct Stored {
    ordinal: usize,
    path: String,
    file: u32,
    entity: String,
    /// `FUNCTION_COUNT` in E by profile number.
    counted: Vec<Option<(Availability, Option<UnavailableReason>)>>,
}

/// The references the units of each profile observed in the analyzed files.
pub(crate) struct SymbolLedger {
    profiles: Vec<String>,
    /// By profile, then by file ledger number.
    files: Vec<HashMap<u32, FileViews>>,
    stored: Vec<Stored>,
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
        let count = profiles.len();
        Self {
            profiles,
            files: (0..count).map(|_| HashMap::new()).collect(),
            stored: Vec::new(),
        }
    }

    /// The references one unit of profile number `profile` observed. `files`
    /// are its analyzed files as ledger numbers (its own file, then its
    /// headers; `None`: excluded, ADR-023).
    pub(crate) fn observe_unit(
        &mut self,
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
            let entry = self.files[profile].entry(file).or_default();
            if at == 0 {
                entry.own = Some(view);
            } else {
                entry.read.insert(view);
            }
        }
        if count != files.len() {
            return Err(AnalyzeError::Analysis(
                "the unit's files and its results differ in number".into(),
            ));
        }
        Ok(())
    }

    /// The file numbered `file` is stored as the `ordinal`th with `values`.
    pub(crate) fn stored(&mut self, ordinal: usize, file: u32, path: &str, values: &[MetricValue]) {
        if self.profiles.is_empty() {
            return;
        }
        let counted = self
            .profiles
            .iter()
            .map(|profile| function_count_e(values, profile))
            .collect();
        self.stored.push(Stored {
            ordinal,
            path: path.to_owned(),
            file,
            entity: path.to_owned(),
            counted,
        });
    }

    /// Hand the values and references of every stored file to `emit`, file by
    /// file, each as it is built (the values of all the files are never held
    /// at once); `paths` are the files' root-relative paths by ledger number.
    /// `emit` gives `false` to stop; this gives whether every file was handed
    /// over.
    pub(crate) fn into_values(
        self,
        paths: &[String],
        emit: &mut dyn FnMut(FileSymbolValues) -> bool,
    ) -> Result<bool, AnalyzeError> {
        let definitions: Vec<BTreeMap<(SymbolKind, String), BTreeSet<u32>>> = self
            .files
            .iter()
            .map(|files| {
                let mut found: BTreeMap<_, BTreeSet<u32>> = BTreeMap::new();
                for (&file, views) in files {
                    for view in views.decided() {
                        for definition in &view.definitions {
                            found.entry(definition.clone()).or_default().insert(file);
                        }
                    }
                }
                found
            })
            .collect();
        let path_of = |file: u32| {
            paths.get(file as usize).cloned().ok_or_else(|| {
                AnalyzeError::Analysis("a reference names a file without a path".into())
            })
        };
        for stored in &self.stored {
            let mut values = Vec::new();
            let mut references = Vec::new();
            for (number, profile) in self.profiles.iter().enumerate() {
                let Some(counted) = stored.counted[number] else {
                    continue;
                };
                let readings = match counted {
                    (Availability::Available, _) => {
                        let mut sets = self.files[number]
                            .get(&stored.file)
                            .into_iter()
                            .flat_map(FileViews::decided)
                            .map(|view| {
                                let references = view.references.as_ref().ok_or_else(|| {
                                    AnalyzeError::Analysis(format!(
                                        "{}: a unit withheld the references of a counted file",
                                        stored.path
                                    ))
                                })?;
                                Ok::<_, AnalyzeError>(
                                    references
                                        .iter()
                                        .map(|reference| resolve(reference, &definitions[number]))
                                        .collect::<BTreeSet<_>>(),
                                )
                            });
                        let first = sets.next().ok_or_else(|| {
                            AnalyzeError::Analysis(format!(
                                "{}: FUNCTION_COUNT is known without a unit",
                                stored.path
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
                            counts(&first, stored.file)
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
                        &stored.entity,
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
                ordinal: stored.ordinal,
                path: stored.path.clone(),
                values,
                references,
            }) {
                return Ok(false);
            }
        }
        Ok(true)
    }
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
/// external-linkage definitions of the same kind and name.
fn resolve(
    reference: &UnitReference,
    definitions: &BTreeMap<(SymbolKind, String), BTreeSet<u32>>,
) -> Resolved {
    let target = match (&reference.target, reference.external) {
        (UnitTarget::File(file), _) => Target::File(*file),
        (UnitTarget::Name, true) => {
            match definitions.get(&(reference.symbol, reference.name.clone())) {
                Some(files) if files.len() == 1 => {
                    Target::File(*files.first().expect("one definition"))
                }
                Some(files) if files.len() >= 2 => Target::Ambiguous,
                _ => Target::External,
            }
        }
        (UnitTarget::Name, false) => Target::External,
    };
    Resolved {
        name: reference.name.clone(),
        symbol: reference.symbol,
        usage: reference.usage,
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
