//! `lcm report` (ADR-021): aggregate a stored snapshot without analyzing again.

use std::path::Path;

use lcm_aggregate::{Aggregator, Request, Stat};
use lcm_core::{GroupLevel, Report};
use lcm_storage::StoredSnapshot;
use serde_json::json;

use crate::failure::Failure;

/// Validate the options, read the snapshot and aggregate it.
pub(crate) fn run(
    db: &Path,
    snapshot: Option<i64>,
    group_by: &str,
    metrics: &[String],
    stats: &[String],
    worst_profile: bool,
) -> Result<Report, Failure> {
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
    // The files go through the aggregator one at a time, in input order; only the
    // running statistics of each group are kept (ADR-015).
    let profiles = stored.profiles().map_err(unreadable)?;
    let mut aggregator =
        Aggregator::new(&request, &profiles).map_err(|e| aggregation_failure(e, db))?;
    for ordinal in 0..stored.file_count() {
        let file = stored.read_file(ordinal).map_err(unreadable)?;
        aggregator
            .add_file(&file)
            .map_err(|e| aggregation_failure(e, db))?;
    }
    aggregator
        .finish(stored.snapshot_id())
        .map_err(|e| aggregation_failure(e, db))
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

fn invalid(option: &str, value: &str) -> Failure {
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
