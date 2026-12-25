//! `lcm report` (ADR-021): aggregate a stored snapshot without analyzing again.

use std::cell::RefCell;
use std::path::Path;

use lcm_aggregate::{Aggregator, Request, Stat, rows_finish_per_file};
use lcm_core::{GroupLevel, ReportRow};
use lcm_storage::StoredSnapshot;
use serde::{
    Serialize, Serializer,
    ser::{Error as _, SerializeSeq},
};
use serde_json::json;

use crate::failure::Failure;

/// A validated `lcm report` request over a stored snapshot, ready to be written.
pub(crate) struct Prepared {
    stored: StoredSnapshot,
    level: GroupLevel,
    files: Vec<(String, usize)>,
    aggregators: RefCell<Vec<Aggregator>>,
}

/// Validate the options and open the snapshot. Nothing is aggregated yet.
pub(crate) fn prepare(
    db: &Path,
    snapshot: Option<i64>,
    group_by: &str,
    metrics: &[String],
    stats: &[String],
    worst_profile: bool,
) -> Result<Prepared, Failure> {
    let request = Request {
        level: level(group_by)?,
        metrics: metrics.to_vec(),
        stats: stats
            .iter()
            .map(|stat| stat_of(stat))
            .collect::<Result<_, _>>()?,
        worst_profile,
    };
    let unreadable = |err: lcm_storage::Error| match err {
        lcm_storage::Error::SnapshotNotFound(requested) => Failure::input(
            "snapshot_not_found",
            err.to_string(),
            json!({"snapshot": requested}),
        ),
        other => Failure::storage(
            format!("cannot read the snapshot from {}: {other}", db.display()),
            json!({"path": db.to_string_lossy()}),
        ),
    };
    let stored = StoredSnapshot::open(db, snapshot).map_err(unreadable)?;
    let profiles = stored.profiles().map_err(unreadable)?;
    let aggregators =
        Aggregator::for_request(&request, &profiles).map_err(|e| aggregation_failure(e, db))?;
    Ok(Prepared {
        level: request.level,
        files: stored.files_by_path().map_err(unreadable)?,
        aggregators: RefCell::new(aggregators),
        stored,
    })
}

impl Prepared {
    /// The `report` envelope. The rows are written as they become final, so a
    /// failure while aggregating or reading the snapshot ends the output like a
    /// write failure: exit 40 and no second envelope (ADR-015).
    pub(crate) fn envelope(&self) -> impl Serialize + '_ {
        Envelope {
            command: "report",
            diagnostics: [],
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
    diagnostics: [(); 0],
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
        let Prepared {
            stored,
            level,
            files,
            aggregators,
        } = self.0;
        let mut aggregators = aggregators.borrow_mut();
        let pass_len = if rows_finish_per_file(*level) {
            1
        } else {
            aggregators.len().max(1)
        };
        let mut seq = s.serialize_seq(None)?;
        for pass in aggregators.chunks_mut(pass_len) {
            for &(_, ordinal) in files {
                let file = stored.read_file(ordinal).map_err(S::Error::custom)?;
                for aggregator in pass.iter_mut() {
                    aggregator.add_file(&file).map_err(S::Error::custom)?;
                    for row in aggregator.finished_rows().map_err(S::Error::custom)? {
                        seq.serialize_element(&sorted(&row)?)?;
                    }
                }
            }
            for aggregator in pass {
                for row in aggregator.finish().map_err(S::Error::custom)? {
                    seq.serialize_element(&sorted(&row)?)?;
                }
            }
        }
        seq.end()
    }
}

/// A row with its keys sorted, as the former `Value` document wrote it.
fn sorted<E: serde::ser::Error>(row: &ReportRow) -> Result<serde_json::Value, E> {
    serde_json::to_value(row).map_err(E::custom)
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
        "file" => Ok(GroupLevel::File),
        "directory" => Ok(GroupLevel::Directory),
        "repository" => Ok(GroupLevel::Repository),
        // G2: needs lcm.toml.
        "module" => Err(unsupported("group-by", group_by)),
        other => Err(invalid("group-by", other)),
    }
}

fn stat_of(stat: &str) -> Result<Stat, Failure> {
    match stat {
        "sum" => Ok(Stat::Sum),
        "min" => Ok(Stat::Min),
        "max" => Ok(Stat::Max),
        "mean" => Ok(Stat::Mean),
        // G2: median, quantiles and top-N.
        "median" | "p90" | "p95" | "count_above_threshold" | "top_n" => {
            Err(unsupported("stats", stat))
        }
        other => Err(invalid("stats", other)),
    }
}
