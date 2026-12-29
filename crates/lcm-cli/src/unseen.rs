//! ADR-093: the headers of a profile with a unit that may not have recorded
//! every file it read. What is decided by the units known to read such a
//! header is not known there, in every ledger by this one judgement.

use std::collections::HashSet;

use lcm_cpp_bridge::EffectiveUnavailableReason;

pub(crate) struct UnseenReads {
    /// By profile number: the reason of the first such unit.
    first: Vec<Option<EffectiveUnavailableReason>>,
    /// (profile number, file number): the file is a unit of the profile.
    units: HashSet<(usize, u32)>,
}

impl UnseenReads {
    pub(crate) fn new(profiles: usize) -> Self {
        Self {
            first: vec![None; profiles],
            units: HashSet::new(),
        }
    }

    /// The unit of the file numbered `own` in profile number `profile`;
    /// `unseen`: why it may not have recorded every file it read.
    pub(crate) fn unit(
        &mut self,
        profile: usize,
        own: u32,
        unseen: Option<EffectiveUnavailableReason>,
    ) {
        self.units.insert((profile, own));
        if let Some(reason) = unseen {
            self.first[profile].get_or_insert(reason);
        }
    }

    /// A database entry of profile number `profile` that could not be analyzed
    /// (ADR-091) read nothing that is known.
    pub(crate) fn lost_entry(&mut self, profile: usize) {
        self.first[profile].get_or_insert(EffectiveUnavailableReason::FrontendError);
    }

    /// Why a unit of the profile may have read the file numbered `file`
    /// unnoticed. `None` for a file that is a unit of the profile itself: it is
    /// decided by the units known to read it.
    pub(crate) fn of(&self, profile: usize, file: u32) -> Option<EffectiveUnavailableReason> {
        self.first[profile].filter(|_| !self.units.contains(&(profile, file)))
    }
}
