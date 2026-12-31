//! The table of `lcm report --format csv|html` (ADR-113): one row for a group and
//! a build profile, the columns of each metric (and of each of its scopes) side by
//! side. The JSON keeps one row per group, metric, scope and profile.

use std::collections::HashMap;

use lcm_aggregate::{Aggregator, rows_finish_per_file};
use lcm_core::{GroupLevel, ProfileSnapshot, ReportRow, Scope, catalog};
use serde_json::{Map, Value};

use super::Prepared;
use crate::csv::{Column, keys};
use crate::rows::Stop;

/// The columns of one scope of one metric.
struct ScopeColumns {
    scope: Scope,
    /// `<METRIC_ID>`, or `<METRIC_ID>_<SCOPE>` for a metric of several scopes.
    prefix: String,
    /// The values are of a build profile: the row of the profile has them.
    profiled: bool,
    /// The statistics of the metric's rows, `entity_count` first.
    stats: Vec<&'static str>,
    evidence: Vec<&'static str>,
    /// `--worst-profile` and a profiled scope: the statistics it is given for.
    worst: Vec<&'static str>,
}

/// What a table has, decided by the options, the catalog and whether the
/// snapshot has build profiles; never by the values.
pub(super) struct Layout {
    level: GroupLevel,
    /// By metric, in the order of the request.
    metrics: Vec<Vec<ScopeColumns>>,
    profiles: Vec<String>,
    /// A row for each profile of the snapshot: a column is of a build profile.
    per_profile: bool,
}

/// The evidence keys a row can have, in the order of the columns.
const EVIDENCE: [&str; 8] = [
    "cycle_modules",
    "denominator_sum",
    "edges",
    "excluded_count",
    "measured_count",
    "not_available_count",
    "numerator_sum",
    "unknown_count",
];

impl Layout {
    pub(super) fn new(
        level: GroupLevel,
        metric_ids: &[String],
        aggregators: &[Aggregator],
        profiles: &[ProfileSnapshot],
        worst_profile: bool,
    ) -> Self {
        let has_profiles = !profiles.is_empty();
        let metrics: Vec<Vec<ScopeColumns>> = metric_ids
            .iter()
            .zip(aggregators)
            .map(|(id, aggregator)| {
                let spec = catalog()
                    .metrics
                    .iter()
                    .find(|metric| &metric.id == id)
                    .expect("a metric the aggregator accepted is in the catalog");
                let mut stats = vec!["entity_count"];
                stats.extend(aggregator.stat_names());
                stats.sort_unstable();
                stats.dedup();
                let ratio = stats.contains(&"ratio");
                let graph = id == "CIRCULAR_DEPENDENCY_COUNT";
                let evidence: Vec<&'static str> = EVIDENCE
                    .into_iter()
                    .filter(|key| match *key {
                        "numerator_sum" | "denominator_sum" => ratio,
                        "cycle_modules" | "edges" => graph,
                        _ => true,
                    })
                    .collect();
                spec.scopes
                    .iter()
                    .filter_map(|&scope| {
                        let profiled = spec.scope_has_profile_values(scope);
                        if profiled && !has_profiles {
                            return None;
                        }
                        let name = serde_json::to_value(scope).expect("a scope serializes");
                        let name = name.as_str().expect("a scope is a string");
                        Some(ScopeColumns {
                            scope,
                            prefix: if spec.scopes.len() > 1 {
                                format!("{id}_{name}")
                            } else {
                                id.clone()
                            },
                            profiled,
                            stats: stats.clone(),
                            evidence: evidence.clone(),
                            worst: if worst_profile && profiled {
                                stats
                                    .iter()
                                    .copied()
                                    .filter(|stat| *stat != "entity_count")
                                    .collect()
                            } else {
                                Vec::new()
                            },
                        })
                    })
                    .collect()
            })
            .collect();
        let per_profile = level != GroupLevel::TranslationUnit
            && metrics.iter().flatten().any(|columns| columns.profiled);
        Self {
            level,
            metrics,
            profiles: profiles
                .iter()
                .map(|profile| profile.build_profile_id.clone())
                .collect(),
            per_profile,
        }
    }

    /// The columns of the table: the group's, the build profile, then the
    /// columns of each metric in the order requested.
    pub(super) fn columns(&self) -> Vec<Column> {
        let mut names: Vec<String> = group_keys(self.level)
            .iter()
            .map(|key| (*key).to_owned())
            .collect();
        names.push("build_profile_id".to_owned());
        for columns in self.metrics.iter().flatten() {
            let prefix = &columns.prefix;
            names.push(format!("{prefix}_availability"));
            names.push(format!("{prefix}_unavailable_reason"));
            names.extend(columns.stats.iter().map(|stat| format!("{prefix}_{stat}")));
            names.extend(
                columns
                    .evidence
                    .iter()
                    .map(|key| format!("{prefix}_evidence_{key}")),
            );
            for stat in &columns.worst {
                for part in WORST {
                    names.push(format!("{prefix}_worst_profile_{stat}_{part}"));
                }
            }
        }
        let single: Vec<[&str; 1]> = names.iter().map(|name| [name.as_str()]).collect();
        let paths: Vec<&[&str]> = single.iter().map(|one| &one[..]).collect();
        keys(&paths)
    }
}

/// The parts of a `--worst-profile` entry, in the order of the columns.
const WORST: [&str; 4] = [
    "value",
    "build_profile_id",
    "availability",
    "unavailable_reason",
];

/// The columns of the group, which the level has (ADR-113).
fn group_keys(level: GroupLevel) -> &'static [&'static str] {
    match level {
        GroupLevel::Function => &["group_path", "group_function_id", "group_function_name"],
        GroupLevel::Macro => &["group_path", "group_macro_id", "group_macro_name"],
        GroupLevel::Record => &[
            "group_path",
            "group_record_id",
            "group_record_name",
            "group_record_aliases",
        ],
        GroupLevel::Variable => &["group_path", "group_variable_id", "group_variable_name"],
        GroupLevel::File | GroupLevel::Directory | GroupLevel::TranslationUnit => &["group_path"],
        GroupLevel::Module => &["group_module"],
        GroupLevel::Repository => &[],
    }
}

/// The values of the group's columns, from a row of the JSON.
fn group_values(level: GroupLevel, row: &ReportRow, out: &mut Map<String, Value>) {
    let group = serde_json::to_value(&row.group).expect("a group serializes");
    for key in group_keys(level) {
        let path: Vec<&str> = key.trim_start_matches("group_").splitn(2, '_').collect();
        let value = match path[..] {
            [one] => group.get(one),
            [one, two] => group.get(one).and_then(|inner| inner.get(two)),
            _ => None,
        };
        out.insert((*key).to_owned(), value.cloned().unwrap_or(Value::Null));
    }
}

/// The rows of the groups a pass has finished, the groups in order.
struct Batch<'a> {
    layout: &'a Layout,
    order: Vec<String>,
    /// By the group, the rows of every metric: (metric, row).
    groups: HashMap<String, Vec<(usize, ReportRow)>>,
}

impl<'a> Batch<'a> {
    fn new(layout: &'a Layout) -> Self {
        Self {
            layout,
            order: Vec::new(),
            groups: HashMap::new(),
        }
    }

    /// The identity of a row's group: not its scope, and not its profile, except
    /// that a translation unit is one of a profile.
    fn key(&self, row: &ReportRow) -> String {
        let mut group = serde_json::to_value(&row.group).expect("a group serializes");
        let object = group.as_object_mut().expect("a group is an object");
        object.remove("scope");
        if self.layout.level != GroupLevel::TranslationUnit {
            object.remove("build_profile_id");
        }
        group.to_string()
    }

    /// Takes the rows of one metric, which are in the order of the groups; a group
    /// the batch has not seen goes after the one before it in these rows.
    fn add(&mut self, metric: usize, rows: Vec<ReportRow>) {
        let mut cursor = 0;
        for row in rows {
            let key = self.key(&row);
            match self.order[cursor..].iter().position(|seen| *seen == key) {
                Some(found) => cursor += found + 1,
                None => {
                    if !self.groups.contains_key(&key) {
                        self.order.insert(cursor, key.clone());
                        cursor += 1;
                    }
                }
            }
            self.groups.entry(key).or_default().push((metric, row));
        }
    }

    /// The table's rows of every group held, in order; the batch is emptied.
    fn write<E>(&mut self, visit: &mut impl FnMut(&Value) -> Result<(), E>) -> Result<(), Stop<E>> {
        let layout = self.layout;
        for key in std::mem::take(&mut self.order) {
            let rows = self.groups.remove(&key).expect("an ordered group is held");
            let profiles: Vec<Option<&str>> = if layout.per_profile {
                layout.profiles.iter().map(|id| Some(id.as_str())).collect()
            } else {
                vec![None]
            };
            for profile in profiles {
                let mut out = Map::new();
                group_values(layout.level, &rows[0].1, &mut out);
                let in_group = (layout.level == GroupLevel::TranslationUnit)
                    .then(|| rows[0].1.group.build_profile_id.as_deref())
                    .flatten();
                let id = profile.or(in_group);
                out.insert("build_profile_id".to_owned(), id.into());
                for (metric, columns) in layout.metrics.iter().enumerate() {
                    for scope in columns {
                        // The values of a build profile are of the row's; the
                        // others are the same in each.
                        let wanted = (scope.profiled && layout.per_profile)
                            .then_some(profile)
                            .flatten();
                        let found = rows.iter().find(|(m, row)| {
                            *m == metric
                                && row.group.scope == scope.scope
                                && (layout.level == GroupLevel::TranslationUnit
                                    || row.group.build_profile_id.as_deref() == wanted)
                        });
                        if let Some((_, row)) = found {
                            fill(scope, row, &mut out);
                        }
                    }
                }
                visit(&Value::Object(out)).map_err(Stop::Visit)?;
            }
        }
        Ok(())
    }
}

/// The columns of one scope of one metric, from its row.
fn fill(columns: &ScopeColumns, row: &ReportRow, out: &mut Map<String, Value>) {
    let prefix = &columns.prefix;
    let mut put = |name: String, value: Value| {
        out.insert(name, value);
    };
    put(
        format!("{prefix}_availability"),
        serde_json::to_value(row.availability).expect("an availability serializes"),
    );
    put(
        format!("{prefix}_unavailable_reason"),
        serde_json::to_value(row.unavailable_reason).expect("a reason serializes"),
    );
    for stat in &columns.stats {
        let value = row.stats.get(*stat).cloned().flatten();
        put(
            format!("{prefix}_{stat}"),
            value.map_or(Value::Null, Value::Number),
        );
    }
    let evidence = serde_json::to_value(&row.evidence).expect("evidence serializes");
    for key in &columns.evidence {
        put(
            format!("{prefix}_evidence_{key}"),
            evidence.get(*key).cloned().unwrap_or(Value::Null),
        );
    }
    for entry in row.worst_profile.iter().flatten() {
        if !columns.worst.contains(&entry.stat.as_str()) {
            continue;
        }
        let entry_value = serde_json::to_value(entry).expect("an entry serializes");
        for part in WORST {
            put(
                format!("{prefix}_worst_profile_{}_{part}", entry.stat),
                entry_value.get(part).cloned().unwrap_or(Value::Null),
            );
        }
    }
}

impl Prepared {
    /// The rows of the table, a group and a profile at a time, in the order of the
    /// groups of the JSON and then the profiles. The files are read in path order;
    /// at the levels whose rows are final file by file, the rows of every metric
    /// of a file are joined and written, and then dropped (ADR-015, ADR-113).
    pub(crate) fn each_table_row<E>(
        &self,
        mut visit: impl FnMut(&Value) -> Result<(), E>,
    ) -> Result<(), Stop<E>> {
        let Prepared {
            stored,
            level,
            files,
            aggregators,
            wide,
            ..
        } = self;
        let mut aggregators = aggregators.borrow_mut();
        let mut batch = Batch::new(wide);
        for &(_, ordinal) in files {
            let file = stored.read_file(ordinal).map_err(Stop::read)?;
            for (metric, aggregator) in aggregators.iter_mut().enumerate() {
                aggregator.add_file(&file).map_err(Stop::read)?;
                batch.add(metric, aggregator.finished_rows().map_err(Stop::read)?);
            }
            if rows_finish_per_file(*level) {
                batch.write(&mut visit)?;
            }
        }
        for (metric, aggregator) in aggregators.iter_mut().enumerate() {
            batch.add(metric, aggregator.finish().map_err(Stop::read)?);
        }
        batch.write(&mut visit)
    }
}
