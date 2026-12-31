//! The life of a configured exception (ADR-036, ADR-107): it excuses through
//! the day `expires` (UTC), and is warned about when that day has passed or
//! when it excused nothing.

use crate::date::Date;

/// The exceptions of a configuration, by their numbers in it.
pub(crate) struct Exceptions {
    in_force: Vec<bool>,
    used: Vec<bool>,
}

/// Why an exception is warned about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lapse {
    Expired,
    Unused,
}

impl Exceptions {
    pub(crate) fn new(expires: impl Iterator<Item = Date>, today: Date) -> Self {
        let in_force: Vec<bool> = expires.map(|expires| expires >= today).collect();
        Self {
            used: vec![false; in_force.len()],
            in_force,
        }
    }

    /// The first exception in force that `covers` says applies.
    pub(crate) fn find(&self, covers: impl Fn(usize) -> bool) -> Option<usize> {
        (0..self.in_force.len()).find(|&at| self.in_force[at] && covers(at))
    }

    /// The exception excused something.
    pub(crate) fn mark_used(&mut self, at: usize) {
        self.used[at] = true;
    }

    /// The exceptions to warn about, in the configuration's order.
    pub(crate) fn lapsed(&self) -> impl Iterator<Item = (usize, Lapse)> + '_ {
        (0..self.in_force.len()).filter_map(|at| {
            if !self.in_force[at] {
                Some((at, Lapse::Expired))
            } else if !self.used[at] {
                Some((at, Lapse::Unused))
            } else {
                None
            }
        })
    }
}
