//! The one completeness judgement (ADR-006): a result is incomplete when any
//! of its values is `not_available` or `unknown`, or when a file's own
//! `analysis_status` is not `complete` (the analysis lost something that has
//! no value to mark, such as a function whose range could not be determined).
//! `not_applicable` (a skipped conditional arm, an empty set) is a correct
//! result, not a gap. So is a profile whose database has no entry for a file
//! (`not_available`/`missing_build_profile`): the file is not built in that
//! configuration, so it is outside the required scope (ADR-006); the value is
//! still output. So is a list the user did not register
//! (`not_available`/`missing_api_list`, ADR-067): `BLOCKING_CALL_COUNT` is
//! outside what was asked for, and the value is still output. So is evidence the
//! user did not give (`not_available`/`missing_evidence`, ADR-074): the stack
//! estimate needs `.su` files, and the value is still output. So is an
//! `unknown` the program's own structure decides, which no input would turn
//! into a value (ADR-006 supplement, #84): a path through recursion, a
//! function pointer or a library function (`recursive_call_path`,
//! `indirect_call_path`, `external_call_path`) and a frame without a bound
//! (`unbounded_dynamic_stack`); the value is still output. The envelope
//! `status` and `--require-complete` both use this. A build profile with a
//! database entry that could not be analyzed (ADR-091) is incomplete too,
//! though no file or value shows it. So is a file the engine gave not even S/P
//! for (ADR-097), which is not in the result.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use lcm_core::{
    AnalysisStatus, Availability, Diagnostic, FileSnapshot, IncompleteCount, MetricValue,
    UnavailableReason, profiles_with_unusable_entries, unusable_entries,
};
use lcm_storage::{Error, StoredSnapshot};

/// The translation units whose analysis is not complete, as (profile, path),
/// each once: the analyzed units in input order, then the database entries
/// that could not be analyzed (ADR-091) and the files without a result
/// (ADR-097). What `lcm impact` and `--summary` (ADR-115) count.
pub(crate) fn incomplete_units(stored: &StoredSnapshot) -> Result<Vec<(String, String)>, Error> {
    let mut units = stored.partial_units()?;
    let diagnostics = stored.snapshot_diagnostics()?;
    units.extend(
        unusable_entries(&diagnostics)
            .map(|(profile, entry)| (profile.to_owned(), entry.path.clone())),
    );
    let mut seen = HashSet::new();
    units.retain(|unit| seen.insert(unit.clone()));
    Ok(units)
}

/// The reason of a file whose `analysis_status` is not `complete` while none
/// of its values says why.
const ANALYSIS_STATUS: &str = "analysis_status";

/// What one reason of an incomplete result took (ADR-103).
#[derive(Debug, Default, PartialEq, Eq)]
struct Cause {
    values: u64,
    /// The input positions of its files.
    files: BTreeSet<usize>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Completeness {
    pub(crate) not_available: usize,
    pub(crate) unknown: usize,
    /// Root-relative paths of the files with such a value or a file status other
    /// than `complete`, in output order.
    pub(crate) files: Vec<String>,
    /// The input position of each entry of `files`, so that results arriving in
    /// any order still list their files in output order.
    ordinals: Vec<usize>,
    /// The build profiles with an unusable database entry (ADR-091) or a file
    /// without a result (ADR-097), sorted.
    pub(crate) unusable_profiles: Vec<String>,
    /// Everything above by why it is incomplete.
    causes: BTreeMap<String, Cause>,
    /// The `file` of each unusable database entry (ADR-091): not among the
    /// analyzed files.
    unusable_files: BTreeSet<String>,
}

impl Completeness {
    /// Judge the diagnostics that are of no file (ADR-091).
    pub(crate) fn observe_unusable(&mut self, diagnostics: &[Diagnostic]) {
        self.unusable_profiles = profiles_with_unusable_entries(diagnostics)
            .into_iter()
            .map(str::to_owned)
            .collect();
        self.unusable_files = unusable_entries(diagnostics)
            .map(|(_, entry)| entry.path.clone())
            .collect();
    }

    /// Judge the `ordinal`th file that has no result (ADR-097), by its
    /// diagnostics.
    pub(crate) fn observe_lost(&mut self, ordinal: usize, diagnostics: &[Diagnostic]) {
        for diagnostic in diagnostics {
            self.list(ordinal, &diagnostic.path);
            self.cause(&diagnostic.code, ordinal);
        }
        for profile in profiles_with_unusable_entries(diagnostics) {
            if let Err(at) = self
                .unusable_profiles
                .binary_search_by(|one| one.as_str().cmp(profile))
            {
                self.unusable_profiles.insert(at, profile.to_owned());
            }
        }
    }

    /// Name the `ordinal`th file among the incomplete ones, once.
    fn list(&mut self, ordinal: usize, path: &str) {
        let at = self.ordinals.partition_point(|&seen| seen < ordinal);
        if self.ordinals.get(at) != Some(&ordinal) {
            self.ordinals.insert(at, ordinal);
            self.files.insert(at, path.to_owned());
        }
    }

    fn cause(&mut self, reason: &str, ordinal: usize) -> &mut Cause {
        let cause = self.causes.entry(reason.to_owned()).or_default();
        cause.files.insert(ordinal);
        cause
    }

    /// Judge the file that is `ordinal`th in the input. Files may arrive in any order.
    pub(crate) fn observe(&mut self, ordinal: usize, file: &FileSnapshot) {
        let before = self.not_available + self.unknown;
        let values = file
            .values
            .iter()
            .chain(file.functions.iter().flat_map(|f| &f.values))
            .chain(file.macros.iter().flat_map(|m| &m.values))
            .chain(file.records.iter().flat_map(|r| &r.values));
        for value in values {
            self.count(ordinal, value);
        }
        let lost_values = self.not_available + self.unknown > before;
        let partial = file.analysis_status != AnalysisStatus::Complete;
        if partial && !lost_values {
            self.cause(ANALYSIS_STATUS, ordinal);
        }
        if partial || lost_values {
            self.list(ordinal, &file.path);
        }
    }

    /// Judge values of the `ordinal`th file that arrive after the file itself
    /// (ADR-026 macro values).
    pub(crate) fn observe_values<'a>(
        &mut self,
        ordinal: usize,
        path: &str,
        values: impl IntoIterator<Item = &'a MetricValue>,
    ) {
        let before = self.not_available + self.unknown;
        for value in values {
            self.count(ordinal, value);
        }
        if self.not_available + self.unknown > before {
            self.list(ordinal, path);
        }
    }

    fn count(&mut self, ordinal: usize, value: &MetricValue) {
        if matches!(
            value.unavailable_reason,
            Some(
                UnavailableReason::MissingBuildProfile
                    | UnavailableReason::MissingApiList
                    | UnavailableReason::MissingEvidence
                    | UnavailableReason::RecursiveCallPath
                    | UnavailableReason::IndirectCallPath
                    | UnavailableReason::ExternalCallPath
                    | UnavailableReason::UnboundedDynamicStack
            )
        ) {
            return;
        }
        match value.availability {
            Availability::NotAvailable => self.not_available += 1,
            Availability::Unknown => self.unknown += 1,
            Availability::Available | Availability::NotApplicable => return,
        }
        if let Some(reason) = value.unavailable_reason {
            self.cause(&crate::analyze::code_tag(&reason), ordinal)
                .values += 1;
        }
    }

    /// `incomplete` of `analyze --summary` (ADR-103), by reason; empty exactly
    /// when the result is complete.
    pub(crate) fn reasons(&self) -> Vec<IncompleteCount> {
        let mut all: BTreeMap<&str, (u64, u64)> = self
            .causes
            .iter()
            .map(|(reason, cause)| (reason.as_str(), (cause.values, cause.files.len() as u64)))
            .collect();
        if !self.unusable_files.is_empty() {
            all.entry(lcm_core::SOURCE_PATH_INVALID).or_default().1 +=
                self.unusable_files.len() as u64;
        }
        all.into_iter()
            .map(|(reason, (values, files))| IncompleteCount {
                reason: reason.to_owned(),
                values,
                files,
            })
            .collect()
    }

    pub(crate) fn is_complete(&self) -> bool {
        self.files.is_empty() && self.unusable_profiles.is_empty()
    }
}
