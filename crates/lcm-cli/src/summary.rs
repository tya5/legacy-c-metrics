//! `lcm analyze --summary` (ADR-088): counts over the stored snapshot, one file
//! at a time.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use lcm_core::{
    AnalyzeSummary, Availability, CacheReport, Diagnostic, DiagnosticCount, IncompleteUnits,
    MetricValue, MissingHeaderCount, UnavailableCount, UnavailableReason, ValueCounts,
};
use lcm_storage::{Error, StoredSnapshot};

use crate::completeness::{Completeness, incomplete_units};

/// The name a value of these enums is written with, the order of the lists.
fn name(value: impl serde::Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

type Key = (Option<String>, String);

#[derive(Default)]
struct Counts {
    values: ValueCounts,
    /// Per profile and reason: the reason, the values and the files.
    unavailable: BTreeMap<Key, (UnavailableReason, u64, u64)>,
}

impl Counts {
    /// Count the values; returns the keys of the unavailable ones.
    fn add<'a>(&mut self, all: impl IntoIterator<Item = &'a MetricValue>) -> BTreeSet<Key> {
        let mut keys = BTreeSet::new();
        for value in all {
            match value.availability {
                Availability::Available => self.values.available += 1,
                Availability::NotApplicable => self.values.not_applicable += 1,
                Availability::NotAvailable | Availability::Unknown => {
                    if value.availability == Availability::Unknown {
                        self.values.unknown += 1;
                    } else {
                        self.values.not_available += 1;
                    }
                    if let Some(reason) = value.unavailable_reason {
                        let key = (value.build_profile_id.clone(), name(reason));
                        self.unavailable
                            .entry(key.clone())
                            .or_insert((reason, 0, 0))
                            .1 += 1;
                        keys.insert(key);
                    }
                }
            }
        }
        keys
    }
}

/// Per profile, severity and code: the number and the first of the diagnostics.
type DiagnosticCounts = BTreeMap<(Option<String>, String, String), (u64, Diagnostic)>;

fn count(diagnostics: &mut DiagnosticCounts, diagnostic: Diagnostic) {
    let key = (
        diagnostic.build_profile_id.clone(),
        name(diagnostic.severity),
        diagnostic.code.clone(),
    );
    diagnostics.entry(key).or_insert((0, diagnostic)).0 += 1;
}

pub(crate) fn read(
    stored: &StoredSnapshot,
    cache: Option<CacheReport>,
    completeness: &Completeness,
) -> Result<AnalyzeSummary, Error> {
    let mut counts = Counts::default();
    let mut diagnostics = DiagnosticCounts::new();
    // Per header name: the units (profile, file) that did not find it.
    let mut missing: BTreeMap<String, BTreeSet<(Option<String>, String)>> = BTreeMap::new();
    // The order of the envelope's `diagnostics`: those of no file first.
    for diagnostic in stored.snapshot_diagnostics()? {
        count(&mut diagnostics, diagnostic);
    }
    for ordinal in 0..stored.file_count() {
        let file = stored.read_file(ordinal)?;
        // The values of the completeness judgement (ADR-006).
        let all = file
            .values
            .iter()
            .chain(file.functions.iter().flat_map(|f| &f.values))
            .chain(file.macros.iter().flat_map(|m| &m.values))
            .chain(file.records.iter().flat_map(|r| &r.values))
            .chain(file.variables.iter().flat_map(|v| &v.values));
        for key in counts.add(all) {
            if let Some(count) = counts.unavailable.get_mut(&key) {
                count.2 += 1;
            }
        }
        for diagnostic in stored.diagnostics_of(ordinal)? {
            if diagnostic.code == MISSING_HEADER {
                missing
                    .entry(header_name(&diagnostic.message).to_owned())
                    .or_default()
                    .insert((diagnostic.build_profile_id.clone(), diagnostic.path.clone()));
            }
            count(&mut diagnostics, diagnostic);
        }
    }
    // The linked artifacts (ADR-079) are not analyzed files.
    for artifact in stored.artifacts()? {
        counts.add(&artifact.values);
    }
    let Counts {
        values,
        unavailable,
    } = counts;
    let mut missing_headers: Vec<MissingHeaderCount> = missing
        .into_iter()
        .map(|(header, units)| MissingHeaderCount {
            header,
            translation_units: units.len() as u64,
        })
        .collect();
    // By name already; the sort is stable.
    missing_headers.sort_by_key(|missing| Reverse(missing.translation_units));
    let mut incomplete_by_profile: BTreeMap<String, (u64, String)> = BTreeMap::new();
    for (profile, path) in incomplete_units(stored)? {
        incomplete_by_profile.entry(profile).or_insert((0, path)).0 += 1;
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
            .into_values()
            .map(|(count, first)| DiagnosticCount {
                build_profile_id: first.build_profile_id.clone(),
                severity: first.severity,
                code: first.code.clone(),
                count,
                first,
            })
            .collect(),
        missing_headers,
        incomplete: completeness.reasons(),
        incomplete_translation_units: incomplete_by_profile
            .into_iter()
            .map(|(build_profile_id, (count, first))| IncompleteUnits {
                build_profile_id,
                count,
                first,
            })
            .collect(),
    })
}

const MISSING_HEADER: &str = "missing_header";

/// The header a `missing_header` diagnostic names. Its message is Clang's, and
/// each of the three of them begins `'NAME' file not found`.
fn header_name(message: &str) -> &str {
    message
        .strip_prefix('\'')
        .and_then(|rest| rest.split_once("' file not found"))
        .map(|(name, _)| name)
        .expect("Clang 18.1.8 names the header it did not find")
}
