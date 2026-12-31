//! What `lcm layout --config` makes of the statuses (ADR-107 section 3): a
//! stored type that is `extended`, `changed`, `removed` or `undecided` fails
//! unless an exception in force covers it.

use std::path::Path;

use lcm_core::{AppliedException, LayoutStatus, LayoutType};

use crate::date::Date;
use crate::exceptions::{Exceptions, Lapse};
use crate::failure::Failure;
use crate::persistent_config::Persistent;

/// The judgement of one comparison.
pub(crate) struct Judge {
    persistent: Persistent,
    exceptions: Exceptions,
    pub(crate) today: Date,
    /// The rows counted as failing.
    pub(crate) failing: u64,
}

impl Judge {
    /// Read `[persistent]`; without a type there is nothing to judge, which is
    /// refused so that a CI job cannot pass by leaving it out.
    pub(crate) fn load(config: &Path, today: Date) -> Result<Self, Failure> {
        let persistent = crate::config::load(Some(config), None)?
            .expect("a configuration given by --config is always loaded")
            .persistent;
        if persistent.types.is_empty() {
            return Err(Failure::invalid_config(
                config,
                Some("persistent.types"),
                format!(
                    "{}: persistent.types: at least one type is needed",
                    config.display()
                ),
            ));
        }
        let exceptions = Exceptions::new(persistent.exceptions.iter().map(|e| e.expires), today);
        Ok(Self {
            persistent,
            exceptions,
            today,
            failing: 0,
        })
    }

    /// The types to compare, as `--type` takes them.
    pub(crate) fn types(&self) -> &[String] {
        &self.persistent.types
    }

    /// Count the row or apply the exception that covers it. `names` says
    /// whether a `[FILE:]NAME` names a definition of the row.
    pub(crate) fn judge(&mut self, row: &mut LayoutType, names: impl Fn(&str) -> bool) {
        if !matches!(
            row.status,
            LayoutStatus::Extended
                | LayoutStatus::Changed
                | LayoutStatus::Removed
                | LayoutStatus::Undecided
        ) {
            return;
        }
        let covering = self
            .exceptions
            .find(|at| names(&self.persistent.exceptions[at].type_name));
        match covering {
            Some(at) => {
                self.exceptions.mark_used(at);
                let exception = &self.persistent.exceptions[at];
                row.exception = Some(AppliedException {
                    reason: exception.reason.clone(),
                    expires: exception.expires.to_string(),
                });
            }
            None => self.failing += 1,
        }
    }

    /// The exceptions past their date and those that excuse nothing, each as
    /// (code, message).
    pub(crate) fn warnings(&self) -> Vec<(&'static str, String)> {
        self.exceptions
            .lapsed()
            .map(|(at, lapse)| {
                let exception = &self.persistent.exceptions[at];
                let name = &exception.type_name;
                match lapse {
                    Lapse::Expired => (
                        "layout_exception_expired",
                        format!(
                            "the exception for the type {name} expired on {}; it is not applied",
                            exception.expires
                        ),
                    ),
                    Lapse::Unused => (
                        "layout_exception_unused",
                        format!("the exception for the type {name} excuses no change"),
                    ),
                }
            })
            .collect()
    }
}
