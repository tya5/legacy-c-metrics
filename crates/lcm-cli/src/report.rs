//! `lcm report` (ADR-021, ADR-040): aggregate a stored snapshot without analyzing again.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use lcm_aggregate::{Aggregator, Request, Stat, rows_finish_per_file};
use lcm_core::{GroupLevel, ReportRow};
use lcm_storage::StoredSnapshot;
use serde::{Serialize, Serializer, ser::SerializeSeq};
use serde_json::{Value, json};

use crate::csv::{Column, keys, per_stat};
use crate::failure::Failure;
use crate::rows::Stop;

/// A validated `lcm report` request over a stored snapshot, ready to be written.
pub(crate) struct Prepared {
    stored: StoredSnapshot,
    level: GroupLevel,
    files: Vec<(String, usize)>,
    aggregators: RefCell<Vec<Aggregator>>,
    /// The statistics a row can carry, by name, sorted: the requested ones and the
    /// ones its metric always gives (`sum`, `ratio`, ...). The columns of `--format csv`.
    stats: Vec<&'static str>,
    worst_profile: bool,
    /// `--group-by module`: how many files belong to no module, and the first of them.
    unassigned: Option<(usize, String)>,
}

/// Validate the options and open the snapshot. Nothing is aggregated yet.
pub(crate) fn prepare(
    db: &Path,
    snapshot: Option<i64>,
    group_by: &str,
    metrics: &[String],
    stats: &[String],
    worst_profile: bool,
    config: Option<&Path>,
) -> Result<Prepared, Failure> {
    let level = level(group_by)?;
    let modules = match (level, config) {
        (GroupLevel::Module, Some(config)) => Some(
            crate::config::load(Some(config), None)?
                .expect("a given configuration file is loaded")
                .modules,
        ),
        (GroupLevel::Module, None) => {
            return Err(Failure::input(
                "invalid_report_option",
                "--group-by module needs --config PATH (the file with [[modules]])",
                json!({"option": "config", "value": null}),
            ));
        }
        (_, Some(config)) => {
            return Err(Failure::input(
                "invalid_report_option",
                "--config is only used with --group-by module",
                json!({"option": "config", "value": config.to_string_lossy()}),
            ));
        }
        (_, None) => None,
    };
    let mut request = Request {
        level,
        metrics: metrics.to_vec(),
        stats: stats
            .iter()
            .map(|stat| stat_of(stat))
            .collect::<Result<_, _>>()?,
        worst_profile,
        modules: None,
    };
    let unreadable = |err| unreadable(db, err);
    let stored = StoredSnapshot::open(db, snapshot).map_err(unreadable)?;
    let profiles = stored.profiles().map_err(unreadable)?;
    let files = stored.files_by_path().map_err(unreadable)?;
    let mut unassigned = None;
    if let (Some(modules), Some(config)) = (modules, config) {
        if modules.is_empty() {
            return Err(Failure::invalid_config(
                config,
                Some("modules"),
                format!(
                    "{}: modules: --group-by module needs at least one [[modules]]",
                    config.display()
                ),
            ));
        }
        let assigned = assign(&modules, &files, config)?;
        unassigned = assigned.unassigned;
        request.modules = Some(Arc::new(assigned.modules));
    }
    let mut aggregators =
        Aggregator::for_request(&request, &profiles).map_err(|e| aggregation_failure(e, db))?;
    let diagnostics = stored.snapshot_diagnostics().map_err(unreadable)?;
    let incomplete = lcm_core::profiles_with_unusable_entries(&diagnostics);
    for aggregator in &mut aggregators {
        aggregator.set_incomplete_profiles(&incomplete);
    }
    let mut names: Vec<&'static str> = request.stats.iter().map(|stat| stat.name()).collect();
    names.extend(aggregators.iter().flat_map(Aggregator::stat_names));
    names.sort_unstable();
    names.dedup();
    Ok(Prepared {
        level: request.level,
        stats: names,
        worst_profile,
        unassigned,
        files,
        aggregators: RefCell::new(aggregators),
        stored,
    })
}

/// Why a snapshot of `db` could not be read.
pub(crate) fn unreadable(db: &Path, err: lcm_storage::Error) -> Failure {
    match err {
        lcm_storage::Error::SnapshotNotFound(requested) => Failure::input(
            "snapshot_not_found",
            err.to_string(),
            json!({"snapshot": requested}),
        ),
        other => Failure::storage(
            format!("cannot read the snapshot from {}: {other}", db.display()),
            json!({"path": db.to_string_lossy()}),
        ),
    }
}

/// The module of each file and the files that belong to none (ADR-040).
pub(crate) struct Assigned {
    pub(crate) modules: BTreeMap<String, String>,
    unassigned: Option<(usize, String)>,
}

/// Assign every file of the snapshot to the one module whose globs match it. A
/// file that matches two modules is an `invalid_config`: no overlap is allowed.
pub(crate) fn assign(
    modules: &[crate::config::ConfigModule],
    files: &[(String, usize)],
    config: &Path,
) -> Result<Assigned, Failure> {
    let mut assigned = BTreeMap::new();
    let mut count = 0;
    let mut first = None;
    for (path, _) in files {
        let mut matching = modules.iter().filter(|module| module.contains(path));
        match (matching.next(), matching.next()) {
            (Some(module), None) => {
                assigned.insert(path.clone(), module.id.clone());
            }
            (Some(one), Some(other)) => {
                return Err(Failure::invalid_config(
                    config,
                    Some("modules"),
                    format!(
                        "{}: modules: {path} is in the modules `{}` and `{}`; a file may be in one module only",
                        config.display(),
                        one.id,
                        other.id
                    ),
                ));
            }
            (None, _) => {
                count += 1;
                first.get_or_insert_with(|| path.clone());
            }
        }
    }
    Ok(Assigned {
        modules: assigned,
        unassigned: first.map(|path| (count, path)),
    })
}

/// The `[[modules]]` of an optional configuration file, for the commands that
/// only name the module of a row.
#[derive(Default)]
pub(crate) struct Modules<'a> {
    config: Option<&'a Path>,
    modules: Vec<crate::config::ConfigModule>,
}

impl<'a> Modules<'a> {
    pub(crate) fn load(config: Option<&'a Path>) -> Result<Self, Failure> {
        let modules = match config {
            Some(path) => crate::config::load(Some(path), None)?
                .map(|config| config.modules)
                .unwrap_or_default(),
            None => Vec::new(),
        };
        Ok(Self { config, modules })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.modules.is_empty()
    }

    /// The module of each file of the snapshot that is in one, by path.
    pub(crate) fn of(
        &self,
        stored: &StoredSnapshot,
        db: &Path,
    ) -> Result<BTreeMap<String, String>, Failure> {
        let Some(config) = self.config.filter(|_| !self.is_empty()) else {
            return Ok(BTreeMap::new());
        };
        let files = stored.files_by_path().map_err(|err| unreadable(db, err))?;
        Ok(assign(&self.modules, &files, config)?.modules)
    }
}

impl Prepared {
    /// The warnings: `(code, message, path)`.
    fn warnings(&self) -> Vec<(&'static str, String, String)> {
        match &self.unassigned {
            Some((count, first)) => vec![(
                "module_unassigned_files",
                format!(
                    "{count} files belong to no module and are in no group; the first is {first}"
                ),
                first.clone(),
            )],
            None => Vec::new(),
        }
    }

    /// The warnings as the lines of stderr under `--format csv`.
    pub(crate) fn stderr_warnings(&self) -> Vec<String> {
        self.warnings()
            .into_iter()
            .map(|(_, message, _)| message)
            .collect()
    }

    /// The document around the table of `--format html` (ADR-048).
    pub(crate) fn html_document(&self) -> crate::html::Document {
        crate::html::Document {
            command: "lcm report",
            rows_title: None,
            summary: vec![
                ("Snapshot", self.stored.snapshot_id().to_string()),
                (
                    "Group by",
                    serde_json::to_value(self.level)
                        .expect("a level serializes")
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                ),
                ("Tool version", env!("CARGO_PKG_VERSION").to_owned()),
            ],
            warnings: self
                .warnings()
                .into_iter()
                .map(|(code, message, _)| (code.to_owned(), message))
                .collect(),
            before: Vec::new(),
            sections: Vec::new(),
        }
    }

    /// The `report` envelope. The rows are written as they become final, so a
    /// failure while aggregating or reading the snapshot ends the output like a
    /// write failure: exit 40 and no second envelope (ADR-015).
    pub(crate) fn envelope(&self) -> impl Serialize + '_ {
        Envelope {
            command: "report",
            diagnostics: self
                .warnings()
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
                .collect(),
            error: None,
            lcm_output_version: 1,
            result: ResultView {
                group_by: self.level,
                rows: Rows(self),
                snapshot_id: self.stored.snapshot_id(),
            },
            status: "complete",
        }
    }
}

/// The keys are in the sorted order of the former `serde_json::Value` document.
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
    group_by: GroupLevel,
    rows: Rows<'a>,
    snapshot_id: i64,
}

/// The rows, in the order of the requested metrics. The files are read in path
/// order, so the rows of function and file groups are final file by file and are
/// written and dropped at once. One pass over the files serves one metric, so
/// the metrics stay in request order; the levels whose rows are only final at the
/// end (directory, repository) keep a few rows and serve all metrics in one pass.
struct Rows<'a>(&'a Prepared);

impl Serialize for Rows<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(None)?;
        self.0
            .each_row(|row| seq.serialize_element(row))
            .map_err(|stop| stop.serializer_error(|err| err))?;
        seq.end()
    }
}

impl Prepared {
    /// Every row as a JSON value (the keys sorted), in the order of the JSON
    /// output; the JSON and the CSV writers both take their rows from here.
    pub(crate) fn each_row<E>(
        &self,
        mut visit: impl FnMut(&Value) -> Result<(), E>,
    ) -> Result<(), Stop<E>> {
        let Prepared {
            stored,
            level,
            files,
            aggregators,
            ..
        } = self;
        let mut aggregators = aggregators.borrow_mut();
        let pass_len = if rows_finish_per_file(*level) {
            1
        } else {
            aggregators.len().max(1)
        };
        for pass in aggregators.chunks_mut(pass_len) {
            for &(_, ordinal) in files {
                let file = stored.read_file(ordinal).map_err(Stop::read)?;
                for aggregator in pass.iter_mut() {
                    aggregator.add_file(&file).map_err(Stop::read)?;
                    for row in aggregator.finished_rows().map_err(Stop::read)? {
                        visit(&sorted(&row)?).map_err(Stop::Visit)?;
                    }
                }
            }
            for aggregator in pass {
                for row in aggregator.finish().map_err(Stop::read)? {
                    visit(&sorted(&row)?).map_err(Stop::Visit)?;
                }
            }
        }
        Ok(())
    }

    /// The columns of `--format csv` (ADR-038): the row keys in order with the
    /// nested objects expanded in place; the statistics in name order, only the
    /// requested ones and `entity_count`; with `--worst-profile` four columns per
    /// requested statistic.
    pub(crate) fn columns(&self) -> Vec<Column> {
        columns(&self.stats, self.worst_profile)
    }
}

/// The columns for the statistics the rows can carry (sorted by name) and `--worst-profile`.
pub(crate) fn columns(requested: &[&str], worst_profile: bool) -> Vec<Column> {
    let mut columns = keys(&[
        &["availability"],
        &["evidence", "cycle_modules"],
        &["evidence", "denominator_sum"],
        &["evidence", "edges"],
        &["evidence", "excluded_count"],
        &["evidence", "measured_count"],
        &["evidence", "not_available_count"],
        &["evidence", "numerator_sum"],
        &["evidence", "unknown_count"],
        &["group", "build_profile_id"],
        &["group", "entity"],
        &["group", "function", "id"],
        &["group", "function", "name"],
        &["group", "macro", "id"],
        &["group", "macro", "name"],
        &["group", "module"],
        &["group", "path"],
        &["group", "record", "aliases"],
        &["group", "record", "id"],
        &["group", "record", "name"],
        &["group", "scope"],
        &["group", "variable", "id"],
        &["group", "variable", "name"],
        &["metric_id"],
    ]);
    let mut stats: Vec<&str> = requested.to_vec();
    stats.push("entity_count");
    stats.sort_unstable();
    stats.dedup();
    for stat in stats {
        columns.extend(keys(&[&["stats", stat]]));
    }
    columns.extend(keys(&[&["unavailable_reason"]]));
    if worst_profile {
        for stat in requested {
            columns.extend(per_stat(
                "worst_profile",
                stat,
                &[
                    "value",
                    "build_profile_id",
                    "availability",
                    "unavailable_reason",
                ],
            ));
        }
    }
    columns
}

/// A row with its keys sorted, as the former `Value` document wrote it.
fn sorted<E>(row: &ReportRow) -> Result<Value, Stop<E>> {
    serde_json::to_value(row).map_err(Stop::read)
}

fn aggregation_failure(err: lcm_aggregate::Error, db: &Path) -> Failure {
    match err {
        lcm_aggregate::Error::UnknownMetric(metric) => invalid("metric", &metric),
        lcm_aggregate::Error::Unsupported { metric_id, reason } => Failure::input(
            "unsupported_aggregation",
            format!("{metric_id} cannot be aggregated: {reason}"),
            json!({"option": "metric", "value": metric_id}),
        ),
        lcm_aggregate::Error::Corrupt(message) => Failure::storage(
            format!("the stored snapshot is inconsistent: {message}"),
            json!({"path": db.to_string_lossy()}),
        ),
    }
}

pub(crate) fn invalid(option: &str, value: &str) -> Failure {
    Failure::input(
        "invalid_report_option",
        format!("--{option}: unknown value `{value}`"),
        json!({"option": option, "value": value}),
    )
}

fn unsupported(option: &str, value: &str) -> Failure {
    Failure::input(
        "unsupported_aggregation",
        format!("--{option} {value} is not supported yet"),
        json!({"option": option, "value": value}),
    )
}

/// Exactly one level (ADR-021). Every row is always split by scope and build
/// profile, so neither is a `--group-by` value.
fn level(group_by: &str) -> Result<GroupLevel, Failure> {
    match group_by {
        "function" => Ok(GroupLevel::Function),
        "macro" => Ok(GroupLevel::Macro),
        "record" => Ok(GroupLevel::Record),
        "variable" => Ok(GroupLevel::Variable),
        "file" => Ok(GroupLevel::File),
        "directory" => Ok(GroupLevel::Directory),
        "repository" => Ok(GroupLevel::Repository),
        "module" => Ok(GroupLevel::Module),
        "translation-unit" => Ok(GroupLevel::TranslationUnit),
        other => Err(invalid("group-by", other)),
    }
}

fn stat_of(stat: &str) -> Result<Stat, Failure> {
    match stat {
        "sum" => Ok(Stat::Sum),
        "min" => Ok(Stat::Min),
        "max" => Ok(Stat::Max),
        "mean" => Ok(Stat::Mean),
        "median" => Ok(Stat::Median),
        "p90" => Ok(Stat::P90),
        "p95" => Ok(Stat::P95),
        // Not built (ADR-040): the gate and `--group-by function` do the work.
        "count_above_threshold" | "top_n" => Err(unsupported("stats", stat)),
        other => Err(invalid("stats", other)),
    }
}
