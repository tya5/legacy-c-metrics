//! The one completeness judgement (ADR-006): a result is incomplete when any
//! of its values is `not_available` or `unknown`, or when a file's own
//! `analysis_status` is not `complete` (the analysis lost something that has
//! no value to mark, such as a function whose range could not be determined).
//! `not_applicable` (a skipped conditional arm, an empty set) is a correct
//! result, not a gap. So is a profile whose database has no entry for a file
//! (`not_available`/`missing_build_profile`): the file is not built in that
//! configuration, so it is outside the required scope (ADR-006); the value is
//! still output. The envelope `status` and `--require-complete` both use
//! this.

use lcm_core::{AnalysisStatus, Availability, MetricValue, Snapshot, UnavailableReason};

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Completeness {
    pub(crate) not_available: usize,
    pub(crate) unknown: usize,
    /// Root-relative paths of the files with such a value or a file status other
    /// than `complete`, in output order.
    pub(crate) files: Vec<String>,
}

impl Completeness {
    pub(crate) fn of(snapshot: &Snapshot) -> Self {
        let mut found = Self::default();
        for file in &snapshot.files {
            let before = found.not_available + found.unknown;
            let values = file
                .values
                .iter()
                .chain(file.functions.iter().flat_map(|f| &f.values));
            for value in values {
                found.count(value);
            }
            if found.not_available + found.unknown > before
                || file.analysis_status != AnalysisStatus::Complete
            {
                found.files.push(file.path.clone());
            }
        }
        found
    }

    fn count(&mut self, value: &MetricValue) {
        if value.unavailable_reason == Some(UnavailableReason::MissingBuildProfile) {
            return;
        }
        match value.availability {
            Availability::NotAvailable => self.not_available += 1,
            Availability::Unknown => self.unknown += 1,
            Availability::Available | Availability::NotApplicable => {}
        }
    }

    pub(crate) fn is_complete(&self) -> bool {
        self.files.is_empty()
    }
}
