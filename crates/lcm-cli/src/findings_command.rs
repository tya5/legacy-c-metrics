//! `lcm findings` (ADR-070): the findings of a stored snapshot (ADR-069), counted,
//! listed, and judged against `[rules] fail_on`. The analysis is not run again.

use std::collections::BTreeMap;
use std::path::Path;

use lcm_core::{
    Availability, FileSnapshot, FindingCount, FindingRow, FindingSeverity, FindingStatus,
    FunctionSnapshot, Incompatibility, IncompatibilityKind, RuleRef, RuleStandard, Unexamined,
};
use lcm_storage::StoredSnapshot;
use serde::{
    Serialize, Serializer,
    ser::{Error as _, SerializeSeq},
};
use serde_json::{Value, json};

use crate::compare::{pair_by_path, unreadable};
use crate::failure::{EXIT_GATE, Failure};
use crate::rows::Stop;

/// What `--base` compares findings by: the function the finding is in, by name; a
/// function with no name by the names of its arms; no function at all.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Owner {
    Outside,
    Named(String),
    Arms(Vec<String>),
}

/// (build profile, rule, owner, macro, message): the key of ADR-070.
type Key = (String, RuleStandard, String, Owner, Option<String>, String);

/// The key of a count: (profile, standard, rule ID, severity).
type CountKey = (String, RuleStandard, String, FindingSeverity);

/// A validated `lcm findings` request over stored snapshots, with the totals of
/// the whole snapshot, ready to be written.
pub(crate) struct Prepared {
    head: StoredSnapshot,
    base: Option<StoredSnapshot>,
    /// The ordinals of the files of the head, in path order, with the base's file
    /// of that path.
    files: Vec<(Option<usize>, usize)>,
    fail_on: Vec<(RuleStandard, String)>,
    incompatibilities: Vec<Incompatibility>,
    totals: Totals,
}

/// What the whole snapshot came to.
#[derive(Default)]
struct Totals {
    /// Per (profile, standard, rule ID, severity): (findings, suppressed, failing).
    counts: BTreeMap<CountKey, (u64, u64, u64)>,
    /// Per (profile, reason): the number of files not examined.
    unexamined: BTreeMap<(String, String), Unexamined>,
    /// The rules of the rows, by their `standard/rule_id`.
    rules: BTreeMap<String, RuleRef>,
    failing: u64,
}

/// Read the configuration and the snapshots, check that they can be compared, and
/// total every finding.
pub(crate) fn prepare(
    db: &Path,
    config: Option<&Path>,
    snapshot: Option<i64>,
    base: Option<i64>,
    allow_incompatible: bool,
) -> Result<Prepared, Failure> {
    let fail_on = match config {
        Some(path) => {
            crate::config::load(Some(path), None)?
                .expect("a configuration given by --config is always loaded")
                .rules
                .fail_on
        }
        None => Vec::new(),
    };
    let unreadable = |err| unreadable(db, err);
    let head = StoredSnapshot::open(db, snapshot).map_err(unreadable)?;
    // ADR-076: the standard of an imported tool is one the snapshot has a SARIF input of.
    let imported: std::collections::BTreeSet<String> = head
        .evidence_inputs()
        .map_err(unreadable)?
        .into_iter()
        .filter_map(|input| input.standard)
        .collect();
    for (index, (standard, _)) in fail_on.iter().enumerate() {
        if !standard.is_builtin() && !imported.contains(standard.as_str()) {
            let path = config.expect("fail_on comes from a configuration");
            return Err(Failure::invalid_config(
                path,
                Some(&format!("rules.fail_on[{index}]")),
                format!(
                    "{}: rules.fail_on[{index}]: the standard `{}` is not `lcm`, `clang` or the standard of a SARIF input of snapshot {}",
                    path.display(),
                    standard.as_str(),
                    head.snapshot_id()
                ),
            ));
        }
    }
    let base = base
        .map(|id| StoredSnapshot::open(db, Some(id)))
        .transpose()
        .map_err(unreadable)?;
    // Only the schema version is compared here: the metrics' formulas are not read.
    let no_formulas = lcm_diff::FormulaVersions::new();
    let mut incompatibilities = match &base {
        Some(base) => lcm_diff::incompatibilities(
            (base.schema_version().map_err(unreadable)?, &no_formulas),
            (head.schema_version().map_err(unreadable)?, &no_formulas),
            &[],
        ),
        None => Vec::new(),
    };
    if let Some(base) = &base
        && !incompatibilities.is_empty()
        && !allow_incompatible
    {
        return Err(Failure::base_mismatch(
            base.snapshot_id(),
            head.snapshot_id(),
            &incompatibilities,
        ));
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
    let mut prepared = Prepared {
        head,
        base,
        files,
        fail_on,
        incompatibilities: Vec::new(),
        totals: Totals::default(),
    };
    prepared.total_up(db)?;
    if let Some(base) = &prepared.base {
        let head_editions = editions(prepared.totals.rules.values());
        let base_editions = prepared.base_editions(db)?;
        for (rule, base_edition) in base_editions {
            if let Some(head_edition) = head_editions.get(&rule)
                && *head_edition != base_edition
            {
                incompatibilities.push(Incompatibility {
                    kind: IncompatibilityKind::RuleEdition,
                    metric_id: None,
                    rule: Some(format!("{}/{}", rule.0.as_str(), rule.1)),
                    base: base_edition,
                    head: head_edition.clone(),
                });
            }
        }
        if !incompatibilities.is_empty() && !allow_incompatible {
            return Err(Failure::base_mismatch(
                base.snapshot_id(),
                prepared.head.snapshot_id(),
                &incompatibilities,
            ));
        }
    }
    prepared.incompatibilities = incompatibilities;
    Ok(prepared)
}

/// The edition of each rule: (standard, rule ID) to edition.
fn editions<'a>(
    rules: impl Iterator<Item = &'a RuleRef>,
) -> BTreeMap<(RuleStandard, String), String> {
    rules
        .map(|rule| {
            (
                (rule.standard.clone(), rule.rule_id.clone()),
                rule.edition.clone(),
            )
        })
        .collect()
}

/// The function of a finding, for the owner and the row's own keys.
fn owner(function: Option<&FunctionSnapshot>) -> Owner {
    match function {
        None => Owner::Outside,
        Some(function) => match &function.name {
            Some(name) => Owner::Named(name.clone()),
            None => Owner::Arms(function.arm_names.clone().unwrap_or_default()),
        },
    }
}

/// The functions of a file by ID, and whether a finding names one the file does not
/// have (a stored snapshot that cannot be read).
fn function_of<'a>(
    functions: &BTreeMap<&str, &'a FunctionSnapshot>,
    file: &FileSnapshot,
    id: Option<&str>,
) -> Result<Option<&'a FunctionSnapshot>, String> {
    match id {
        None => Ok(None),
        Some(id) => functions.get(id).copied().map(Some).ok_or_else(|| {
            format!(
                "a finding in {} names the function {id}, which the file does not have",
                file.path
            )
        }),
    }
}

fn function_index(file: &FileSnapshot) -> BTreeMap<&str, &FunctionSnapshot> {
    file.functions
        .iter()
        .map(|function| (function.id.as_str(), function))
        .collect()
}

/// How many findings of each key a file has.
fn key_counts(file: &FileSnapshot) -> Result<BTreeMap<Key, u64>, String> {
    let functions = function_index(file);
    let mut counts = BTreeMap::new();
    for finding in &file.findings {
        let function = function_of(&functions, file, finding.function_id.as_deref())?;
        let key = (
            finding.build_profile_id.clone(),
            finding.rule.standard.clone(),
            finding.rule.rule_id.clone(),
            owner(function),
            finding.macro_name.clone(),
            finding.message.clone(),
        );
        *counts.entry(key).or_insert(0) += 1;
    }
    Ok(counts)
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

    /// The editions of the rules the base has findings of, one pass over its files.
    fn base_editions(
        &self,
        db: &Path,
    ) -> Result<BTreeMap<(RuleStandard, String), String>, Failure> {
        let base = self.base.as_ref().expect("editions are read for a base");
        let unreadable = |err| unreadable(db, err);
        let mut found = BTreeMap::new();
        for (_, ordinal) in base.files_by_path().map_err(unreadable)? {
            for finding in base.read_file(ordinal).map_err(unreadable)?.findings {
                found
                    .entry((finding.rule.standard, finding.rule.rule_id))
                    .or_insert(finding.rule.edition);
            }
        }
        Ok(found)
    }

    /// The findings of one file as rows, in the order of ADR-070.
    fn scan(
        &self,
        base: Option<&FileSnapshot>,
        head: &FileSnapshot,
    ) -> Result<Vec<FindingRow>, String> {
        // With a base: what the base's file had (nothing, when it had no such file).
        let before = match (&self.base, base) {
            (None, _) => None,
            (Some(_), Some(base)) => Some(key_counts(base)?),
            (Some(_), None) => Some(BTreeMap::new()),
        };
        let now = before.as_ref().map(|_| key_counts(head)).transpose()?;
        let functions = function_index(head);
        let mut rows = Vec::with_capacity(head.findings.len());
        for finding in &head.findings {
            let function = function_of(&functions, head, finding.function_id.as_deref())?;
            let status = match (&before, &now) {
                (Some(before), Some(now)) => {
                    let key = (
                        finding.build_profile_id.clone(),
                        finding.rule.standard.clone(),
                        finding.rule.rule_id.clone(),
                        owner(function),
                        finding.macro_name.clone(),
                        finding.message.clone(),
                    );
                    let in_base = before.get(&key).copied().unwrap_or(0);
                    Some(if now[&key] <= in_base {
                        FindingStatus::Existing
                    } else {
                        FindingStatus::New
                    })
                }
                _ => None,
            };
            let listed = self.fail_on.iter().any(|(standard, id)| {
                *standard == finding.rule.standard && *id == finding.rule.rule_id
            });
            rows.push(FindingRow {
                arm_names: function
                    .filter(|function| function.name.is_none())
                    .and_then(|function| function.arm_names.clone()),
                build_profile_id: finding.build_profile_id.clone(),
                column: finding.position[1],
                entity_id: finding.function_id.clone(),
                evidence_input: finding.evidence_input,
                failing: listed
                    && finding.suppression.is_none()
                    && status != Some(FindingStatus::Existing),
                line: finding.position[0],
                macro_name: finding.macro_name.clone(),
                message: finding.message.clone(),
                path: head.path.clone(),
                rule: finding.rule.clone(),
                severity: finding.severity,
                status,
                suppression: finding.suppression.clone(),
                symbol: function.and_then(|function| function.name.clone()),
            });
        }
        rows.sort_by(|a, b| {
            (
                &a.build_profile_id,
                a.line,
                a.column,
                &a.rule.standard,
                &a.rule.rule_id,
                &a.message,
            )
                .cmp(&(
                    &b.build_profile_id,
                    b.line,
                    b.column,
                    &b.rule.standard,
                    &b.rule.rule_id,
                    &b.message,
                ))
        });
        Ok(rows)
    }

    /// Read the files in path order and total them: one pass, nothing but the totals
    /// kept (ADR-015). The rows are made again when written.
    fn total_up(&mut self, db: &Path) -> Result<(), Failure> {
        let mut totals = Totals::default();
        for &(base, head) in &self.files {
            let unreadable = |err| unreadable(db, err);
            let head = self.head.read_file(head).map_err(unreadable)?;
            let base = self.base_file(base).map_err(unreadable)?;
            let rows = self.scan(base.as_ref(), &head).map_err(|message| {
                Failure::storage(
                    format!("cannot read the snapshots from {}: {message}", db.display()),
                    json!({"path": db.to_string_lossy()}),
                )
            })?;
            for row in rows {
                let counts = totals
                    .counts
                    .entry((
                        row.build_profile_id.clone(),
                        row.rule.standard.clone(),
                        row.rule.rule_id.clone(),
                        row.severity,
                    ))
                    .or_default();
                counts.0 += 1;
                counts.1 += u64::from(row.suppression.is_some());
                counts.2 += u64::from(row.failing);
                totals.failing += u64::from(row.failing);
                totals
                    .rules
                    .entry(format!(
                        "{}/{}",
                        row.rule.standard.as_str(),
                        row.rule.rule_id
                    ))
                    .or_insert(row.rule);
            }
            for availability in &head.findings_availability {
                if availability.availability == Availability::Available {
                    continue;
                }
                let reason = availability
                    .unavailable_reason
                    .map(|reason| serde_json::to_value(reason).expect("a reason serializes"))
                    .and_then(|reason| reason.as_str().map(str::to_owned))
                    .unwrap_or_default();
                totals
                    .unexamined
                    .entry((availability.build_profile_id.clone(), reason))
                    .or_insert_with(|| Unexamined {
                        build_profile_id: availability.build_profile_id.clone(),
                        files: 0,
                        reason: availability.unavailable_reason,
                    })
                    .files += 1;
            }
        }
        self.totals = totals;
        Ok(())
    }

    /// 30 when a finding counts as failing, else 0.
    pub(crate) fn exit(&self) -> u8 {
        if self.totals.failing > 0 {
            EXIT_GATE
        } else {
            0
        }
    }

    pub(crate) fn has_base(&self) -> bool {
        self.base.is_some()
    }

    /// The rules of the rows, sorted by `standard/rule_id`.
    pub(crate) fn rules(&self) -> impl Iterator<Item = (&str, &RuleRef)> {
        self.totals
            .rules
            .iter()
            .map(|(id, rule)| (id.as_str(), rule))
    }

    /// The warnings: the snapshots' versions. Each is (code, message).
    pub(crate) fn warnings(&self) -> Vec<(&'static str, String)> {
        if self.incompatibilities.is_empty() {
            return Vec::new();
        }
        vec![(
            "incompatible_base",
            format!(
                "the snapshots differ in {} versions; the differences are in result.incompatibilities",
                self.incompatibilities.len()
            ),
        )]
    }

    /// The warnings as the lines of stderr under `--format csv`, which has no
    /// `result.incompatibilities` to point to.
    pub(crate) fn stderr_warnings(&self) -> Vec<String> {
        self.warnings()
            .into_iter()
            .map(|_| crate::compare::describe(&self.incompatibilities))
            .collect()
    }

    /// The warnings as the `diagnostics` of an envelope.
    fn diagnostics(&self) -> Vec<Value> {
        self.warnings()
            .into_iter()
            .map(|(code, message)| {
                json!({
                    "build_profile_id": null,
                    "code": code,
                    "location": null,
                    "message": message,
                    "path": null,
                    "severity": "warning",
                    "source_range": null,
                })
            })
            .collect()
    }

    fn counts(&self) -> Vec<FindingCount> {
        self.totals
            .counts
            .iter()
            .map(
                |((profile, standard, rule_id, severity), &(findings, suppressed, failing))| {
                    FindingCount {
                        build_profile_id: profile.clone(),
                        failing,
                        findings,
                        rule_id: rule_id.clone(),
                        severity: *severity,
                        standard: standard.clone(),
                        suppressed,
                    }
                },
            )
            .collect()
    }

    fn unexamined(&self) -> Vec<&Unexamined> {
        self.totals.unexamined.values().collect()
    }

    /// The `findings` envelope. The rows are written as the files are read again, so
    /// a failure to read a snapshot ends the output like a write failure: exit 40
    /// and no second envelope (ADR-015).
    pub(crate) fn envelope(&self) -> impl Serialize + '_ {
        Envelope {
            command: "findings",
            diagnostics: self.diagnostics(),
            error: None,
            lcm_output_version: 1,
            result: ResultView {
                base_snapshot_id: self.base.as_ref().map(StoredSnapshot::snapshot_id),
                counts: self.counts(),
                fail_on: self
                    .fail_on
                    .iter()
                    .map(|(standard, id)| format!("{}:{id}", standard.as_str()))
                    .collect(),
                findings: Rows(self),
                incompatibilities: &self.incompatibilities,
                snapshot_id: self.head.snapshot_id(),
                unexamined: self.unexamined(),
            },
            status: "complete",
        }
    }

    /// The findings as JSON values (the keys sorted), in the order of the JSON
    /// output, for the CSV writer.
    pub(crate) fn each_value<E>(
        &self,
        mut visit: impl FnMut(&Value) -> Result<(), E>,
    ) -> Result<(), Stop<E>> {
        self.each_row(|row| {
            let row = serde_json::to_value(row).expect("a finding serializes");
            visit(&row)
        })
    }

    /// The columns of `--format csv`: the keys of a finding of
    /// `schemas/findings.schema.json` in order, nested keys joined by `_` (ADR-038).
    /// The counts and the unexamined files are not in the CSV.
    pub(crate) fn columns() -> Vec<crate::csv::Column> {
        crate::csv::keys(&[
            &["arm_names"],
            &["build_profile_id"],
            &["column"],
            &["entity_id"],
            &["evidence_input"],
            &["failing"],
            &["line"],
            &["macro"],
            &["message"],
            &["path"],
            &["rule", "edition"],
            &["rule", "rule_id"],
            &["rule", "standard"],
            &["severity"],
            &["status"],
            &["suppression", "exclusion"],
            &["suppression", "reason"],
            &["symbol"],
        ])
    }

    /// The document around the table of `--format html` (ADR-048): the summary, the
    /// warnings with their codes, the counts and the unexamined files.
    pub(crate) fn html_document(&self) -> crate::html::Document {
        let mut summary = vec![("Snapshot", self.head.snapshot_id().to_string())];
        if let Some(base) = &self.base {
            summary.push(("Base snapshot", base.snapshot_id().to_string()));
        }
        summary.push(("Tool version", env!("CARGO_PKG_VERSION").to_owned()));
        let warnings = self
            .warnings()
            .into_iter()
            .map(|(code, _)| {
                (
                    code.to_owned(),
                    crate::compare::describe(&self.incompatibilities),
                )
            })
            .collect();
        let name = |value: Value| value.as_str().unwrap_or_default().to_owned();
        let counts = self
            .counts()
            .into_iter()
            .map(|count| {
                vec![
                    count.build_profile_id,
                    count.standard.as_str().to_owned(),
                    count.rule_id,
                    name(serde_json::to_value(count.severity).expect("a severity serializes")),
                    count.findings.to_string(),
                    count.suppressed.to_string(),
                    count.failing.to_string(),
                ]
            })
            .collect();
        let unexamined = self
            .unexamined()
            .into_iter()
            .map(|entry| {
                vec![
                    entry.build_profile_id.clone(),
                    name(serde_json::to_value(entry.reason).expect("a reason serializes")),
                    entry.files.to_string(),
                ]
            })
            .collect();
        crate::html::Document {
            command: "lcm findings",
            summary,
            warnings,
            sections: vec![
                crate::html::Section {
                    id: "counts",
                    title: "Counts",
                    header: vec![
                        "build_profile_id",
                        "standard",
                        "rule_id",
                        "severity",
                        "findings",
                        "suppressed",
                        "failing",
                    ],
                    rows: counts,
                },
                crate::html::Section {
                    id: "unexamined",
                    title: "Files whose findings were not examined",
                    header: vec!["build_profile_id", "reason", "files"],
                    rows: unexamined,
                },
            ],
        }
    }

    /// Hand each finding to `visit`, file by file in path order; only the file being
    /// read is held.
    pub(crate) fn each_row<E>(
        &self,
        mut visit: impl FnMut(&FindingRow) -> Result<(), E>,
    ) -> Result<(), Stop<E>> {
        for &(base, head) in &self.files {
            let head = self.head.read_file(head).map_err(Stop::read)?;
            let base = self.base_file(base).map_err(Stop::read)?;
            for row in self.scan(base.as_ref(), &head).map_err(Stop::read)? {
                visit(&row).map_err(Stop::Visit)?;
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
    counts: Vec<FindingCount>,
    fail_on: Vec<String>,
    findings: Rows<'a>,
    incompatibilities: &'a [Incompatibility],
    snapshot_id: i64,
    unexamined: Vec<&'a Unexamined>,
}

struct Rows<'a>(&'a Prepared);

impl Serialize for Rows<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(None)?;
        self.0
            .each_row(|row| {
                // Through `Value` for the sorted key order of every document.
                let row = serde_json::to_value(row).map_err(S::Error::custom)?;
                seq.serialize_element(&row)
            })
            .map_err(|stop| stop.serializer_error(|err| err))?;
        seq.end()
    }
}
