//! `lcm gate` (ADR-036): the values of a stored snapshot, checked against the
//! thresholds of the configuration file. The analysis is not run again.

use std::path::Path;

use lcm_core::{
    AppliedException, Availability, EntityKind, FileSnapshot, GateRule, MetricValue, Violation,
    ViolationStatus,
};
use lcm_storage::StoredSnapshot;
use serde::{
    Serialize, Serializer,
    ser::{Error as _, SerializeSeq},
};
use serde_json::{Number, Value, json};

use crate::compare::{pair_by_path, unreadable};
use crate::date::Date;
use crate::failure::{EXIT_GATE, Failure};
use crate::gate_config::{Exception, GateConfig, Rule};
pub(crate) use crate::rows::Stop;

/// `--format`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum Format {
    Json,
    Sarif,
    Csv,
    Html,
}

/// The UTC date of the system clock: the day the exceptions are judged on.
pub(crate) fn today() -> Result<Date, Failure> {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| {
            Failure::input(
                "system_clock",
                format!("the system clock is before 1970: {err}"),
                json!({}),
            )
        })?
        .as_secs();
    Ok(Date::from_unix_seconds(seconds))
}

/// A validated `lcm gate` request over stored snapshots, with the totals of the
/// whole check, ready to be written.
pub(crate) struct Prepared {
    head: StoredSnapshot,
    base: Option<StoredSnapshot>,
    config: GateConfig,
    /// The metrics of the rules, without repeats.
    metrics: Vec<String>,
    /// The ordinals of the files of the head, in path order, with the base's file
    /// of that path.
    files: Vec<(Option<usize>, usize)>,
    today: Date,
    /// Which exceptions are in force (not past their `expires`).
    in_force: Vec<bool>,
    incompatibilities: Vec<lcm_core::Incompatibility>,
    totals: Totals,
}

/// What the whole snapshot came to.
struct Totals {
    /// Per rule, in the configuration's order.
    rules: Vec<GateRule>,
    /// Which exceptions excused a violation.
    used: Vec<bool>,
}

/// One violation found in a file.
struct Found {
    violation: Violation,
    rule: usize,
    /// The exception in force that excuses it.
    exception: Option<usize>,
    /// Whether it counts towards exit 30.
    failing: bool,
}

/// The checks of one file.
struct Scan {
    /// Per rule: (checked, unchecked).
    counts: Vec<(u64, u64)>,
    violations: Vec<Found>,
}

/// Read the configuration and the snapshots, check that they can be compared, and
/// check every value. `today` is the date the exceptions' expiry is judged on.
pub(crate) fn prepare(
    db: &Path,
    config: &Path,
    snapshot: Option<i64>,
    base: Option<i64>,
    allow_incompatible: bool,
    today: Date,
) -> Result<Prepared, Failure> {
    let loaded = crate::config::load(Some(config), None)?
        .expect("a configuration given by --config is always loaded");
    let gate = loaded.gate;
    if gate.rules.is_empty() {
        return Err(Failure::invalid_config(
            config,
            Some("gate.rules"),
            format!(
                "{}: gate.rules: at least one [[gate.rules]] table is needed",
                config.display()
            ),
        ));
    }
    let unreadable = |err| unreadable(db, err);
    let head = StoredSnapshot::open(db, snapshot).map_err(unreadable)?;
    let base = base
        .map(|id| StoredSnapshot::open(db, Some(id)))
        .transpose()
        .map_err(unreadable)?;
    let mut metrics: Vec<String> = Vec::new();
    for rule in &gate.rules {
        if !metrics.contains(&rule.metric) {
            metrics.push(rule.metric.clone());
        }
    }
    let mut incompatibilities = Vec::new();
    if let Some(base) = &base {
        incompatibilities = lcm_diff::incompatibilities(
            (
                base.schema_version().map_err(unreadable)?,
                &base.formula_versions().map_err(unreadable)?,
            ),
            (
                head.schema_version().map_err(unreadable)?,
                &head.formula_versions().map_err(unreadable)?,
            ),
            &metrics,
        );
        if !incompatibilities.is_empty() && !allow_incompatible {
            return Err(Failure::base_mismatch(
                base.snapshot_id(),
                head.snapshot_id(),
                &incompatibilities,
            ));
        }
    }
    let head_files = head.files_by_path().map_err(unreadable)?;
    let files = match &base {
        Some(base) => pair_by_path(base.files_by_path().map_err(unreadable)?, head_files)
            .into_iter()
            .filter_map(|(base, head)| head.map(|head| (base, head)))
            .collect(),
        None => head_files
            .into_iter()
            .map(|(_, ordinal)| (None, ordinal))
            .collect(),
    };
    let in_force = gate
        .exceptions
        .iter()
        .map(|exception| exception.expires >= today)
        .collect();
    let mut prepared = Prepared {
        head,
        base,
        metrics,
        files,
        today,
        in_force,
        incompatibilities,
        totals: Totals {
            rules: gate
                .rules
                .iter()
                .map(|rule| GateRule {
                    metric_id: rule.metric.clone(),
                    entity: rule.entity,
                    profile: rule.profile.clone(),
                    max: rule.max.clone(),
                    checked: 0,
                    unchecked: 0,
                    violations: 0,
                    failing: 0,
                })
                .collect(),
            used: vec![false; gate.exceptions.len()],
        },
        config: gate,
    };
    prepared.total_up(db)?;
    Ok(prepared)
}

/// head > base, as numbers: whole numbers as integers, the rest as floating point.
fn exceeds(value: &Number, limit: &Number) -> bool {
    match (value.as_i64(), limit.as_i64()) {
        (Some(value), Some(limit)) => value > limit,
        _ => value.as_f64() > limit.as_f64(),
    }
}

/// The number of an available value.
fn number(value: &MetricValue) -> Option<&Number> {
    (value.availability == Availability::Available)
        .then_some(value.value.as_ref())
        .flatten()
}

impl Prepared {
    fn base_file(
        &self,
        ordinal: Option<usize>,
    ) -> Result<Option<FileSnapshot>, lcm_storage::Error> {
        match (&self.base, ordinal) {
            (Some(base), Some(ordinal)) => base.read_file(ordinal).map(Some),
            _ => Ok(None),
        }
    }

    /// Check one file of the head against the rules.
    fn scan(&self, base: Option<&FileSnapshot>, head: &FileSnapshot) -> Scan {
        let rules = &self.config.rules;
        let mut scan = Scan {
            counts: vec![(0, 0); rules.len()],
            violations: Vec::new(),
        };
        lcm_diff::head_values(base, head, &self.metrics, |found| {
            let value = found.value;
            let Some(rule) = rules.iter().position(|rule| {
                rule.covers(
                    &value.metric_id,
                    value.entity_kind,
                    value.build_profile_id.as_deref(),
                )
            }) else {
                return;
            };
            let Rule { max, .. } = &rules[rule];
            let Some(measured) = number(value) else {
                if matches!(
                    value.availability,
                    Availability::NotAvailable | Availability::Unknown
                ) {
                    scan.counts[rule].1 += 1;
                }
                return;
            };
            scan.counts[rule].0 += 1;
            if !exceeds(measured, max) {
                return;
            }
            let base_value = found.base.and_then(number);
            let status = self.base.as_ref().map(|_| match base_value {
                Some(before) if exceeds(before, max) => {
                    if exceeds(measured, before) {
                        ViolationStatus::Worsened
                    } else {
                        ViolationStatus::Existing
                    }
                }
                _ => ViolationStatus::New,
            });
            // An exception names a function or macro; a violation of the file is
            // excused only by one without `symbol`. A function whose name varies by
            // arm has no name: any of its arm names excuses it (Issue #71).
            let exception = self
                .config
                .exceptions
                .iter()
                .enumerate()
                .position(|(at, e)| {
                    self.in_force[at]
                        && e.path == head.path
                        && e.metric == value.metric_id
                        && match value.entity_kind {
                            EntityKind::File => e.symbol.is_none(),
                            _ => e.symbol.as_deref().is_some_and(|symbol| {
                                found.symbol == Some(symbol)
                                    || (found.symbol.is_none()
                                        && found
                                            .arm_names
                                            .is_some_and(|names| names.iter().any(|n| n == symbol)))
                            }),
                        }
                });
            let applied = exception.map(|at| {
                let Exception {
                    reason, expires, ..
                } = &self.config.exceptions[at];
                AppliedException {
                    reason: reason.clone(),
                    expires: expires.to_string(),
                }
            });
            scan.violations.push(Found {
                failing: applied.is_none() && status != Some(ViolationStatus::Existing),
                rule,
                exception,
                violation: Violation {
                    metric_id: value.metric_id.clone(),
                    scope: value.scope,
                    entity: value.entity_kind,
                    source: head.path.clone(),
                    symbol: found.symbol.map(str::to_owned),
                    arm_names: found.arm_names.map(<[String]>::to_vec),
                    entity_id: value.entity_id.clone(),
                    build_profile_id: value.build_profile_id.clone(),
                    value: measured.clone(),
                    max: max.clone(),
                    base_value: base_value.cloned(),
                    status,
                    exception: applied,
                    source_range: found.source_range,
                },
            });
        });
        scan
    }

    /// Read the files in path order and total the counts: one pass, nothing but
    /// the totals kept (ADR-015). The violations are scanned again when written.
    fn total_up(&mut self, db: &Path) -> Result<(), Failure> {
        let mut totals = Totals {
            rules: std::mem::take(&mut self.totals.rules),
            used: std::mem::take(&mut self.totals.used),
        };
        for &(base, head) in &self.files {
            let unreadable = |err| unreadable(db, err);
            let head = self.head.read_file(head).map_err(unreadable)?;
            let base = self.base_file(base).map_err(unreadable)?;
            let scan = self.scan(base.as_ref(), &head);
            for (rule, (checked, unchecked)) in totals.rules.iter_mut().zip(&scan.counts) {
                rule.checked += checked;
                rule.unchecked += unchecked;
            }
            for found in &scan.violations {
                let rule = &mut totals.rules[found.rule];
                rule.violations += 1;
                rule.failing += u64::from(found.failing);
                if let Some(at) = found.exception {
                    totals.used[at] = true;
                }
            }
        }
        self.totals = totals;
        Ok(())
    }

    /// 30 when a violation counts as failing, else 0.
    pub(crate) fn exit(&self) -> u8 {
        if self.totals.rules.iter().any(|rule| rule.failing > 0) {
            EXIT_GATE
        } else {
            0
        }
    }

    /// The warnings: the snapshots' versions, the exceptions past their date, the
    /// exceptions that excuse nothing. Each is (code, message, path).
    pub(crate) fn warnings(&self) -> Vec<(&'static str, String, Option<String>)> {
        let mut warnings = Vec::new();
        if !self.incompatibilities.is_empty() {
            warnings.push((
                "incompatible_base",
                format!(
                    "the snapshots differ in {} versions; the differences are in result.incompatibilities",
                    self.incompatibilities.len()
                ),
                None,
            ));
        }
        for (at, exception) in self.config.exceptions.iter().enumerate() {
            let target = format!(
                "{} of {} in {}",
                exception.metric,
                exception.symbol.as_deref().unwrap_or("the file"),
                exception.path
            );
            if !self.in_force[at] {
                warnings.push((
                    "gate_exception_expired",
                    format!(
                        "the exception for {target} expired on {}; it is not applied",
                        exception.expires
                    ),
                    Some(exception.path.clone()),
                ));
            } else if !self.totals.used[at] {
                warnings.push((
                    "gate_exception_unused",
                    format!("the exception for {target} excuses no violation"),
                    Some(exception.path.clone()),
                ));
            }
        }
        warnings
    }

    /// The warnings as the lines of stderr under `--format csv`, which has no
    /// `result.incompatibilities` to point to.
    pub(crate) fn stderr_warnings(&self) -> Vec<String> {
        self.warnings()
            .into_iter()
            .map(|(code, message, _)| {
                if code == "incompatible_base" {
                    crate::compare::describe(&self.incompatibilities)
                } else {
                    message
                }
            })
            .collect()
    }

    /// The warnings as the `diagnostics` of an envelope.
    fn diagnostics(&self) -> Vec<Value> {
        self.warnings()
            .into_iter()
            .map(|(code, message, path)| {
                json!({
                    "build_profile_id": null,
                    "code": code,
                    "location": null,
                    "message": message,
                    "path": path,
                    "severity": "warning",
                    "source_range": null,
                })
            })
            .collect()
    }

    /// The `gate` envelope. The violations are written as the files are read again,
    /// so a failure to read a snapshot ends the output like a write failure: exit 40
    /// and no second envelope (ADR-015).
    pub(crate) fn envelope(&self) -> impl Serialize + '_ {
        Envelope {
            command: "gate",
            diagnostics: self.diagnostics(),
            error: None,
            lcm_output_version: 1,
            result: ResultView {
                base_snapshot_id: self.base.as_ref().map(StoredSnapshot::snapshot_id),
                evaluated_on: self.today,
                incompatibilities: &self.incompatibilities,
                rules: self
                    .totals
                    .rules
                    .iter()
                    // Through `Value` for the sorted key order of every document.
                    .map(|rule| serde_json::to_value(rule).expect("a rule serializes"))
                    .collect(),
                snapshot_id: self.head.snapshot_id(),
                violations: Violations(self),
            },
            status: "complete",
        }
    }

    /// The rules' totals, for the SARIF run.
    pub(crate) fn rules(&self) -> &[GateRule] {
        &self.totals.rules
    }

    /// The violations as JSON values (the keys sorted), in the order of the JSON
    /// output, for the CSV writer.
    pub(crate) fn each_row<E>(
        &self,
        mut visit: impl FnMut(&Value) -> Result<(), E>,
    ) -> Result<(), Stop<E>> {
        self.each_violation(|violation, _| {
            let row = serde_json::to_value(violation).expect("a violation serializes");
            visit(&row)
        })
    }

    /// The columns of `--format csv`: the keys of a violation of
    /// `schemas/gate.schema.json` in order, `exception` and a range in place
    /// (ADR-038). The rules' totals are not in the CSV.
    pub(crate) fn columns() -> Vec<crate::csv::Column> {
        use crate::csv::{keys, range};
        let mut columns = keys(&[
            &["arm_names"],
            &["base_value"],
            &["build_profile_id"],
            &["entity"],
            &["entity_id"],
            &["exception", "reason"],
            &["exception", "expires"],
            &["max"],
            &["metric_id"],
            &["scope"],
            &["source"],
        ]);
        columns.extend(range("source_range"));
        columns.extend(keys(&[&["status"], &["symbol"], &["value"]]));
        columns
    }

    /// The document around the table of `--format html` (ADR-048): the summary, the
    /// warnings with their codes, and the totals of each rule.
    pub(crate) fn html_document(&self) -> crate::html::Document {
        let mut summary = vec![("Snapshot", self.head.snapshot_id().to_string())];
        if let Some(base) = &self.base {
            summary.push(("Base snapshot", base.snapshot_id().to_string()));
        }
        summary.push(("Evaluated on", self.today.to_string()));
        summary.push(("Tool version", env!("CARGO_PKG_VERSION").to_owned()));
        let warnings = self
            .warnings()
            .into_iter()
            .map(|(code, message, _)| {
                let message = if code == "incompatible_base" {
                    crate::compare::describe(&self.incompatibilities)
                } else {
                    message
                };
                (code.to_owned(), message)
            })
            .collect();
        let rules = self
            .totals
            .rules
            .iter()
            .map(|rule| {
                vec![
                    rule.metric_id.clone(),
                    serde_json::to_value(rule.entity)
                        .expect("an entity serializes")
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    rule.profile.clone().unwrap_or_default(),
                    rule.max.to_string(),
                    rule.checked.to_string(),
                    rule.unchecked.to_string(),
                    rule.violations.to_string(),
                    rule.failing.to_string(),
                ]
            })
            .collect();
        crate::html::Document {
            command: "lcm gate",
            summary,
            warnings,
            sections: vec![crate::html::Section {
                id: "rules",
                title: "Rules",
                header: vec![
                    "metric_id",
                    "entity",
                    "profile",
                    "max",
                    "checked",
                    "unchecked",
                    "violations",
                    "failing",
                ],
                rows: rules,
            }],
        }
    }

    pub(crate) fn has_base(&self) -> bool {
        self.base.is_some()
    }

    /// Hand each violation to `visit`, file by file in path order; only the file
    /// being checked is held.
    pub(crate) fn each_violation<E>(
        &self,
        mut visit: impl FnMut(&Violation, bool) -> Result<(), E>,
    ) -> Result<(), Stop<E>> {
        for &(base, head) in &self.files {
            let head = self.head.read_file(head).map_err(Stop::read)?;
            let base = self.base_file(base).map_err(Stop::read)?;
            for found in self.scan(base.as_ref(), &head).violations {
                visit(&found.violation, found.failing).map_err(Stop::Visit)?;
            }
        }
        Ok(())
    }
}

/// The keys are in sorted order, like every other envelope.
#[derive(Serialize)]
struct Envelope<'a> {
    command: &'static str,
    diagnostics: Vec<Value>,
    error: Option<()>,
    lcm_output_version: u32,
    result: ResultView<'a>,
    status: &'static str,
}

#[derive(Serialize)]
struct ResultView<'a> {
    base_snapshot_id: Option<i64>,
    evaluated_on: Date,
    incompatibilities: &'a [lcm_core::Incompatibility],
    rules: Vec<Value>,
    snapshot_id: i64,
    violations: Violations<'a>,
}

struct Violations<'a>(&'a Prepared);

impl Serialize for Violations<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(None)?;
        self.0
            .each_violation(|violation, _| {
                let row = serde_json::to_value(violation).map_err(S::Error::custom)?;
                seq.serialize_element(&row)
            })
            .map_err(|stop| stop.serializer_error(|err| err))?;
        seq.end()
    }
}

#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;
