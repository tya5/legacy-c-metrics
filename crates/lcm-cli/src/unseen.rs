//! ADR-093: the headers of a profile with a unit that may not have recorded
//! every file it read. What is decided by the units known to read such a
//! header is not known there, in every ledger by this one judgement.

use std::collections::HashSet;

pub(crate) struct UnseenReads {
    /// By profile number: it has such a unit.
    unseen: Vec<bool>,
    /// (profile number, file number): the file is a unit of the profile.
    units: HashSet<(usize, u32)>,
}

impl UnseenReads {
    pub(crate) fn new(profiles: usize) -> Self {
        Self {
            unseen: vec![false; profiles],
            units: HashSet::new(),
        }
    }

    /// The unit of the file numbered `own` in profile number `profile`;
    /// `unseen`: it may not have recorded every file it read.
    pub(crate) fn unit(&mut self, profile: usize, own: u32, unseen: bool) {
        self.units.insert((profile, own));
        self.unseen[profile] |= unseen;
    }

    /// A database entry of profile number `profile` that could not be analyzed
    /// (ADR-091) read nothing that is known.
    pub(crate) fn lost_entry(&mut self, profile: usize) {
        self.unseen[profile] = true;
    }

    /// Whether a unit of the profile may have read the file numbered `file`
    /// unnoticed. Not for a file that is a unit of the profile itself: it is
    /// decided by the units known to read it.
    pub(crate) fn hides(&self, profile: usize, file: u32) -> bool {
        self.unseen[profile] && !self.units.contains(&(profile, file))
    }
}
