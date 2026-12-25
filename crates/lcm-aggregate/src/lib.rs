//! 保存済みスナップショットの集計（G1、ADR-021、`docs/aggregation.md`）。
//!
//! 扱う集約分類は`unique-source additive`、`function distribution`、
//! `defined max/mean`の3つだけで、ほかは[`Error::Unsupported`]とする。

use std::collections::BTreeMap;

use lcm_core::{
    AggregationClass, Availability, CatalogStatus, EntityKind, Evidence, FileSnapshot, Group,
    GroupFunction, GroupLevel, MetricValue, Report, ReportRow, Scope, Snapshot, UnavailableReason,
    WorstProfile, catalog,
};
use serde_json::Number;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stat {
    Sum,
    Min,
    Max,
    Mean,
}

impl Stat {
    fn name(self) -> &'static str {
        match self {
            Self::Sum => "sum",
            Self::Min => "min",
            Self::Max => "max",
            Self::Mean => "mean",
        }
    }
}

pub struct Request {
    pub level: GroupLevel,
    pub metrics: Vec<String>,
    /// 度数分布の指標に出す統計。加算指標は`sum`、`defined max/mean`は定義の統計を常に出す。
    pub stats: Vec<Stat>,
    pub worst_profile: bool,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("{0} is not a metric of the catalog")]
    UnknownMetric(String),
    #[error("{metric_id} cannot be aggregated in G1 ({reason})")]
    Unsupported { metric_id: String, reason: String },
    #[error("{0}")]
    Corrupt(String),
}

/// How one metric is aggregated: which stored values feed it, and which
/// statistics it defines.
struct Plan {
    /// The stored metric whose values are aggregated.
    source: String,
    /// Whether function-entity values only (`function distribution`, and the
    /// `defined max/mean` metrics that are recomputed from functions).
    functions_only: bool,
    stats: Vec<Stat>,
}

fn plan(metric_id: &str, requested: &[Stat]) -> Result<Plan, Error> {
    let spec = catalog()
        .metrics
        .iter()
        .find(|metric| metric.id == metric_id)
        .ok_or_else(|| Error::UnknownMetric(metric_id.to_owned()))?;
    let unsupported = |reason: String| Error::Unsupported {
        metric_id: metric_id.to_owned(),
        reason,
    };
    if spec.catalog_status != CatalogStatus::Implemented {
        return Err(unsupported("it is not implemented".into()));
    }
    match spec.aggregation_class {
        AggregationClass::UniqueSourceAdditive => Ok(Plan {
            source: metric_id.to_owned(),
            functions_only: false,
            stats: vec![Stat::Sum],
        }),
        AggregationClass::FunctionDistribution => Ok(Plan {
            source: metric_id.to_owned(),
            functions_only: true,
            stats: [Stat::Sum, Stat::Min, Stat::Max, Stat::Mean]
                .into_iter()
                .filter(|stat| requested.contains(stat))
                .collect(),
        }),
        AggregationClass::DefinedMaxMean => {
            // Recomputed from the underlying function values (catalog §11).
            let (source, stat) = match metric_id {
                "S_MAX" => ("S_COMPLEXITY", Stat::Max),
                "S_AVERAGE" => ("S_COMPLEXITY", Stat::Mean),
                "MAX_FUNCTION_LOC" => ("FUNCTION_LOC", Stat::Max),
                "AVG_FUNCTION_LOC" => ("FUNCTION_LOC", Stat::Mean),
                other => return Err(unsupported(format!("no underlying metric for {other}"))),
            };
            Ok(Plan {
                source: source.to_owned(),
                functions_only: true,
                stats: vec![stat],
            })
        }
        class => Err(unsupported(format!("aggregation class {class:?}"))),
    }
}

/// Where a value lies in the snapshot.
struct Feed<'a> {
    value: &'a MetricValue,
    file: &'a FileSnapshot,
    /// The function (ordinal in the file, id, name) of a function value.
    function: Option<(usize, &'a str, &'a str)>,
}

/// An ordered group key; the derived order is the output order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Repository,
    Directory(String),
    File(String),
    Function(String, usize),
}

struct Cell<'a> {
    function: Option<GroupFunction>,
    values: Vec<&'a MetricValue>,
}

pub fn aggregate(
    snapshot_id: i64,
    snapshot: &Snapshot,
    request: &Request,
) -> Result<Report, Error> {
    let mut rows = Vec::new();
    for metric_id in &request.metrics {
        let plan = plan(metric_id, &request.stats)?;
        let mut cells: BTreeMap<(Key, usize, usize), Cell> = BTreeMap::new();
        let mut scopes = BTreeMap::new();
        for feed in feeds(snapshot, &plan) {
            let scope = feed.value.scope;
            let profile = match &feed.value.build_profile_id {
                None => 0,
                Some(id) => {
                    1 + snapshot
                        .profiles
                        .iter()
                        .position(|p| &p.build_profile_id == id)
                        .ok_or_else(|| {
                            Error::Corrupt(format!("{metric_id} names the unknown profile {id}"))
                        })?
                }
            };
            scopes.insert(scope as usize, scope);
            for (key, function) in keys(request.level, &feed) {
                cells
                    .entry((key, scope as usize, profile))
                    .or_insert_with(|| Cell {
                        function,
                        values: Vec::new(),
                    })
                    .values
                    .push(feed.value);
            }
        }
        let first = rows.len();
        for ((key, scope, profile), cell) in &cells {
            rows.push(row(
                request.level,
                metric_id,
                &plan,
                key,
                scopes[scope],
                (*profile > 0).then(|| snapshot.profiles[profile - 1].build_profile_id.clone()),
                cell,
            )?);
        }
        if request.worst_profile {
            attach_worst_profiles(&mut rows[first..], metric_id, &plan);
        }
    }
    Ok(Report {
        snapshot_id,
        group_by: request.level,
        rows,
    })
}

/// The stored values that feed a metric, in snapshot order.
fn feeds<'a>(snapshot: &'a Snapshot, plan: &Plan) -> Vec<Feed<'a>> {
    let mut feeds = Vec::new();
    for file in &snapshot.files {
        if !plan.functions_only {
            for value in &file.values {
                if value.metric_id == plan.source {
                    feeds.push(Feed {
                        value,
                        file,
                        function: None,
                    });
                }
            }
        }
        for (ordinal, function) in file.functions.iter().enumerate() {
            for value in &function.values {
                if value.metric_id == plan.source && value.entity_kind == EntityKind::Function {
                    feeds.push(Feed {
                        value,
                        file,
                        function: Some((ordinal, function.id.as_str(), function.name.as_str())),
                    });
                }
            }
        }
    }
    feeds
}

/// The groups a value belongs to at a level. A value belongs to no group of a
/// finer level than its own entity (a file's value is in no function group).
fn keys(level: GroupLevel, feed: &Feed) -> Vec<(Key, Option<GroupFunction>)> {
    let path = &feed.file.path;
    match level {
        GroupLevel::Function => feed
            .function
            .map(|(ordinal, id, name)| {
                vec![(
                    Key::Function(path.clone(), ordinal),
                    Some(GroupFunction {
                        id: id.to_owned(),
                        name: name.to_owned(),
                    }),
                )]
            })
            .unwrap_or_default(),
        GroupLevel::File => vec![(Key::File(path.clone()), None)],
        GroupLevel::Directory => {
            // Every directory above the file, the root last ("." ).
            let mut directories = Vec::new();
            let mut rest = path.as_str();
            while let Some((parent, _)) = rest.rsplit_once('/') {
                directories.push((Key::Directory(parent.to_owned()), None));
                rest = parent;
            }
            directories.push((Key::Directory(".".to_owned()), None));
            directories
        }
        GroupLevel::Repository => vec![(Key::Repository, None)],
    }
}

fn row(
    level: GroupLevel,
    metric_id: &str,
    plan: &Plan,
    key: &Key,
    scope: Scope,
    build_profile_id: Option<String>,
    cell: &Cell,
) -> Result<ReportRow, Error> {
    let group = Group {
        entity: level,
        path: match key {
            Key::Repository => None,
            Key::Directory(path) | Key::File(path) | Key::Function(path, _) => Some(path.clone()),
        },
        function: cell.function.clone(),
        scope,
        build_profile_id,
    };
    // The target set: a skipped arm (`not_applicable`) and a file the profile's
    // database does not list (`missing_build_profile`) are not part of it.
    let (set, excluded): (Vec<&MetricValue>, Vec<&MetricValue>) =
        cell.values.iter().partition(|value| {
            value.availability != Availability::NotApplicable
                && value.unavailable_reason != Some(UnavailableReason::MissingBuildProfile)
        });
    let count = |wanted: Availability| {
        set.iter()
            .filter(|value| value.availability == wanted)
            .count() as u64
    };
    let evidence = Evidence {
        measured_count: count(Availability::Available),
        unknown_count: count(Availability::Unknown),
        not_available_count: count(Availability::NotAvailable),
        excluded_count: excluded.len() as u64,
    };
    let names: Vec<&str> = plan.stats.iter().map(|stat| stat.name()).collect();
    let mut stats: BTreeMap<String, Option<Number>> = names
        .iter()
        .map(|name| ((*name).to_owned(), None))
        .collect();
    stats.insert("entity_count".to_owned(), None);

    let (availability, unavailable_reason) = if set.is_empty() {
        // Nothing to aggregate: null, never 0 (aggregation.md §4.2).
        (
            Availability::NotApplicable,
            Some(UnavailableReason::NotApplicable),
        )
    } else if let Some(gap) = set
        .iter()
        .find(|value| value.availability != Availability::Available)
    {
        // Never a statistic over the measured part only: the first gap decides.
        (gap.availability, gap.unavailable_reason)
    } else {
        let numbers = set
            .iter()
            .map(|value| {
                value
                    .value
                    .as_ref()
                    .and_then(Number::as_i64)
                    .ok_or_else(|| {
                        Error::Corrupt(format!("{metric_id}: a value is not a whole number"))
                    })
            })
            .collect::<Result<Vec<i64>, _>>()?;
        let sum: i64 = numbers.iter().sum();
        for stat in &plan.stats {
            let value = match stat {
                Stat::Sum => Number::from(sum),
                Stat::Min => Number::from(*numbers.iter().min().expect("nonempty")),
                Stat::Max => Number::from(*numbers.iter().max().expect("nonempty")),
                Stat::Mean => {
                    Number::from_f64(sum as f64 / numbers.len() as f64).expect("a finite mean")
                }
            };
            stats.insert(stat.name().to_owned(), Some(value));
        }
        stats.insert("entity_count".to_owned(), Some(Number::from(numbers.len())));
        (Availability::Available, None)
    };
    Ok(ReportRow {
        group,
        metric_id: metric_id.to_owned(),
        stats,
        availability,
        unavailable_reason,
        evidence,
        worst_profile: None,
    })
}

/// `--worst-profile` (ADR-021): per group and statistic, the profile with the
/// greatest value (the earlier profile on a tie); unavailable when any profile
/// of the group has no value for it. Profiles whose set is empty do not take part.
fn attach_worst_profiles(rows: &mut [ReportRow], metric_id: &str, plan: &Plan) {
    // The rows of one group (path, function, scope) that differ by profile.
    type GroupId = (Option<String>, Option<String>, usize);
    let mut groups: BTreeMap<GroupId, Vec<usize>> = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        if row.group.build_profile_id.is_some() {
            let id = (
                row.group.path.clone(),
                row.group.function.as_ref().map(|f| f.id.clone()),
                row.group.scope as usize,
            );
            groups.entry(id).or_default().push(index);
        }
    }
    for members in groups.values() {
        let worst: Vec<WorstProfile> = plan
            .stats
            .iter()
            .map(|stat| {
                let name = stat.name();
                let taking_part: Vec<&ReportRow> = members
                    .iter()
                    .map(|&i| &rows[i])
                    .filter(|row| row.availability != Availability::NotApplicable)
                    .collect();
                let unavailable = |row: &ReportRow| WorstProfile {
                    metric_id: metric_id.to_owned(),
                    stat: name.to_owned(),
                    value: None,
                    availability: row.availability,
                    unavailable_reason: row.unavailable_reason,
                    build_profile_id: row.group.build_profile_id.clone(),
                };
                if let Some(gap) = taking_part
                    .iter()
                    .find(|row| row.availability != Availability::Available)
                {
                    return unavailable(gap);
                }
                let mut best: Option<(&ReportRow, f64)> = None;
                for row in &taking_part {
                    let value = row.stats[name]
                        .as_ref()
                        .and_then(Number::as_f64)
                        .expect("an available row has its statistic");
                    if best.is_none_or(|(_, current)| value > current) {
                        best = Some((row, value));
                    }
                }
                match best {
                    Some((row, _)) => WorstProfile {
                        metric_id: metric_id.to_owned(),
                        stat: name.to_owned(),
                        value: row.stats[name].clone(),
                        availability: Availability::Available,
                        unavailable_reason: None,
                        build_profile_id: row.group.build_profile_id.clone(),
                    },
                    None => WorstProfile {
                        metric_id: metric_id.to_owned(),
                        stat: name.to_owned(),
                        value: None,
                        availability: Availability::NotApplicable,
                        unavailable_reason: Some(UnavailableReason::NotApplicable),
                        build_profile_id: None,
                    },
                }
            })
            .collect();
        for &i in members {
            rows[i].worst_profile = Some(worst.clone());
        }
    }
}

#[cfg(test)]
mod tests;
