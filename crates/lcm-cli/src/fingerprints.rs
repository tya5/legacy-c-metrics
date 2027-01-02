//! ADR-119: the fingerprint of what one profile compiles of a function or a
//! variable, from the ones its translation units gave.

use std::collections::BTreeSet;

use lcm_core::CompiledFunction;
use lcm_cpp_bridge::{EffectiveMeasurement, EffectiveUnavailableReason};
use sha2::{Digest, Sha256};

use crate::analyze::unavailable;
use crate::headers::skipped;

/// What the units of one profile compiled of one function.
#[derive(Default)]
pub(crate) struct CompiledUse {
    /// The first unit that read the function and did not establish what it
    /// compiled of it: its position in the input, and why.
    unavailable: Option<(usize, EffectiveUnavailableReason)>,
    fingerprints: BTreeSet<String>,
}

impl CompiledUse {
    /// What one unit gives: its E of the function and its fingerprints, none
    /// when no E function corresponds.
    pub(crate) fn of_unit(effective: &EffectiveMeasurement, compiled: &[String]) -> Self {
        let mut found = Self::default();
        found.observe(0, effective, compiled);
        found
    }

    pub(crate) fn observe(
        &mut self,
        ordinal: usize,
        effective: &EffectiveMeasurement,
        compiled: &[String],
    ) {
        self.fingerprints.extend(compiled.iter().cloned());
        if let EffectiveMeasurement::Unavailable { reason } = effective
            && compiled.is_empty()
            && !skipped(effective)
            && self.unavailable.is_none()
        {
            self.unavailable = Some((ordinal, *reason));
        }
    }

    /// The function's entry for the profile; `None` when the profile does not
    /// compile it. `withheld`: a unit whose error withheld every E it would
    /// have given.
    pub(crate) fn entry(
        &self,
        profile_id: &str,
        withheld: Option<(usize, EffectiveUnavailableReason)>,
    ) -> Option<CompiledFunction> {
        // An input holds a file once, so two units never have one position.
        let first = self
            .unavailable
            .into_iter()
            .chain(withheld)
            .min_by_key(|(ordinal, _)| *ordinal);
        let reason = first.map(|(_, reason)| unavailable(reason).1);
        if reason.is_none() && self.fingerprints.is_empty() {
            return None;
        }
        Some(CompiledFunction {
            build_profile_id: profile_id.to_owned(),
            compiled_sha256: reason.is_none().then(|| combined(&self.fingerprints)),
            unavailable_reason: reason,
        })
    }
}

/// The one fingerprint of a definition the units (or the readings of one unit)
/// gave `fingerprints`, at least one: whatever order they come in.
pub(crate) fn combined(fingerprints: &BTreeSet<String>) -> String {
    let mut all = fingerprints.iter();
    match (all.next(), all.next()) {
        (Some(only), None) => only.clone(),
        _ => {
            let mut hash = Sha256::new();
            for one in fingerprints {
                hash.update(one.as_bytes());
                hash.update(b"\n");
            }
            format!("sha256:{:x}", hash.finalize())
        }
    }
}
