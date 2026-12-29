//! `lcm analyze --summary` (ADR-088): counts over the stored snapshot, one file
//! at a time.

use std::collections::{BTreeMap, BTreeSet};

use lcm_core::{
    AnalyzeSummary, Availability, CacheReport, DiagnosticCount, DiagnosticSeverity,
    UnavailableCount, UnavailableReason, ValueCounts,
};
use lcm_storage::{Error, StoredSnapshot};

/// The name a value of these enums is written with, the order of the lists.
fn name(value: impl serde::Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub(crate) fn read(
    stored: &StoredSnapshot,
    cache: Option<CacheReport>,
) -> Result<AnalyzeSummary, Error> {
    let mut values = ValueCounts::default();
    let mut unavailable: BTreeMap<(Option<String>, String), (UnavailableReason, u64, u64)> =
        BTreeMap::new();
    let mut diagnostics: BTreeMap<(Option<String>, String, String), (DiagnosticSeverity, u64)> =
        BTreeMap::new();
    for ordinal in 0..stored.file_count() {
        let file = stored.read_file(ordinal)?;
        // The values of the completeness judgement (ADR-006).
        let all = file
            .values
            .iter()
            .chain(file.functions.iter().flat_map(|f| &f.values))
            .chain(file.macros.iter().flat_map(|m| &m.values))
            .chain(file.records.iter().flat_map(|r| &r.values));
        let mut in_file = BTreeSet::new();
        for value in all {
            match value.availability {
                Availability::Available => values.available += 1,
                Availability::NotApplicable => values.not_applicable += 1,
                Availability::NotAvailable | Availability::Unknown => {
                    if value.availability == Availability::Unknown {
                        values.unknown += 1;
                    } else {
                        values.not_available += 1;
                    }
                    if let Some(reason) = value.unavailable_reason {
                        let key = (value.build_profile_id.clone(), name(reason));
                        unavailable.entry(key.clone()).or_insert((reason, 0, 0)).1 += 1;
                        in_file.insert(key);
                    }
                }
            }
        }
        for key in in_file {
            if let Some(count) = unavailable.get_mut(&key) {
                count.2 += 1;
            }
        }
        for diagnostic in stored.diagnostics_of(ordinal)? {
            let key = (
                diagnostic.build_profile_id,
                name(diagnostic.severity),
                diagnostic.code,
            );
            diagnostics.entry(key).or_insert((diagnostic.severity, 0)).1 += 1;
        }
    }
    Ok(AnalyzeSummary {
        snapshot_id: Some(stored.snapshot_id()),
        profiles: stored.profiles()?,
        cache,
        files: stored.file_count() as u64,
        values,
        unavailable: unavailable
            .into_iter()
            .map(
                |((build_profile_id, _), (unavailable_reason, values, files))| UnavailableCount {
                    build_profile_id,
                    unavailable_reason,
                    values,
                    files,
                },
            )
            .collect(),
        diagnostics: diagnostics
            .into_iter()
            .map(
                |((build_profile_id, _, code), (severity, count))| DiagnosticCount {
                    build_profile_id,
                    severity,
                    code,
                    count,
                },
            )
            .collect(),
    })
}
