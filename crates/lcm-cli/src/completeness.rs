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

use lcm_core::{AnalysisStatus, Availability, FileSnapshot, MetricValue, UnavailableReason};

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
}

impl Completeness {
    /// Judge the file that is `ordinal`th in the input. Files may arrive in any order.
    pub(crate) fn observe(&mut self, ordinal: usize, file: &FileSnapshot) {
        let before = self.not_available + self.unknown;
        let values = file
            .values
            .iter()
            .chain(file.functions.iter().flat_map(|f| &f.values));
        for value in values {
            self.count(value);
        }
        if self.not_available + self.unknown > before
            || file.analysis_status != AnalysisStatus::Complete
        {
            let at = self.ordinals.partition_point(|&seen| seen < ordinal);
            self.ordinals.insert(at, ordinal);
            self.files.insert(at, file.path.clone());
        }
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
