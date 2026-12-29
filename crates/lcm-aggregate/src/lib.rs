//! 保存済みスナップショットの集計（G1・G2、ADR-021、ADR-040、`docs/aggregation.md`）。
//!
//! 扱う集約分類は`unique-source additive`、`function distribution`、
//! `macro distribution`、`defined max/mean`、`extrema`、`ratio`の6つだけで、ほかは
//! [`Error::Unsupported`]とする（ADR-021、ADR-031、ADR-040）。
//! まとめ方のない分類も、値を持つentityそのものの単位（カタログの`entity_kinds`）では、
//! 保存した値と可用性をそのまま1行に出す（ADR-094）。
//!
//! ファイルを一つずつ[`Aggregator::add_file`]へ渡して流し込む。保持するのは
//! （グループ、scope、ビルド構成）ごとの途中の統計だけで、スナップショット全体は
//! メモリに置かない。functionとfileのグループは、そのファイルを足し終えた時点で行が確定する
//! ので、[`Aggregator::finished_rows`]で取り出して解放できる（ADR-015）。
//!
//! どのentityの値がどのグループに入るか（ADR-021の補足、ADR-031）: `function`は関数の値、
//! `macro`はマクロ定義の値だけ。`file`・`directory`・`repository`は、ファイルごとに、
//! その指標で最も粗いentityの値（ファイルの値、なければ関数の値）だけを使う。
//! マクロ定義の値は、マクロ定義だけが持つ指標のときだけ入る。

use std::collections::BTreeMap;
use std::sync::Arc;

mod module_graph;
use module_graph::ModuleGraph;

use lcm_core::{
    AggregationClass, Availability, CatalogStatus, EntityKind, Evidence, FileSnapshot, Group,
    GroupFunction, GroupLevel, GroupMacro, GroupRecord, GroupVariable, MetricValue,
    ProfileSnapshot, RecordSnapshot, ReportRow, Scope, UnavailableReason, VariableSnapshot,
    WorstProfile, catalog,
};
use serde_json::Number;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stat {
    Sum,
    Min,
    Max,
    Mean,
    /// 最近順位（nearest-rank）の値。`median`は順位`ceil(n/2)`、`pN`は順位`ceil(N/100 × n)`（ADR-040）。
    Median,
    P90,
    P95,
    /// `sum(分子) / sum(分母)`。比率の指標だけが出す統計で、`--stats`では指定できない（ADR-040）。
    Ratio,
}

impl Stat {
    pub fn name(self) -> &'static str {
        match self {
            Self::Sum => "sum",
            Self::Min => "min",
            Self::Max => "max",
            Self::Mean => "mean",
            Self::Median => "median",
            Self::P90 => "p90",
            Self::P95 => "p95",
            Self::Ratio => "ratio",
        }
    }

    /// The nearest-rank percentile of this statistic, if it is one.
    fn percentile(self) -> Option<u64> {
        match self {
            Self::Median => Some(50),
            Self::P90 => Some(90),
            Self::P95 => Some(95),
            _ => None,
        }
    }
}

/// The nearest-rank value of `percentile` (a percent) in `sorted`, which is not
/// empty: the value at rank `ceil(percentile / 100 × n)`, never interpolated.
fn nearest_rank(sorted: &[i64], percentile: u64) -> i64 {
    let n = sorted.len() as u64;
    let rank = (percentile * n).div_ceil(100).max(1);
    sorted[rank as usize - 1]
}

pub struct Request {
    pub level: GroupLevel,
    pub metrics: Vec<String>,
    /// 度数分布の指標に出す統計。加算指標は`sum`、`defined max/mean`は定義の統計を常に出す。
    pub stats: Vec<Stat>,
    pub worst_profile: bool,
    /// The module of each file by its path, for `--group-by module` (ADR-040). A
    /// file that is not in it belongs to no module group.
    pub modules: Option<Arc<BTreeMap<String, String>>>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("{0} is not a metric of the catalog")]
    UnknownMetric(String),
    #[error("{metric_id} cannot be aggregated ({reason})")]
    Unsupported { metric_id: String, reason: String },
    #[error("{0}")]
    Corrupt(String),
}

/// The entities whose values feed a metric in the groups of a file or coarser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    /// The file's own values only: the rows of a metric the file holds (ADR-094).
    File,
    /// The coarsest entity of the file that has the metric: the file's own
    /// values, else its functions' values (ADR-021).
    Coarsest,
    /// Function values only (`function distribution`, and the `defined
    /// max/mean` metrics recomputed from functions).
    Functions,
    /// Macro definition values (ADR-031).
    Macros,
    /// Struct/union definition values (ADR-054).
    Records,
    /// Variable definition values (ADR-085).
    Variables,
}

/// How one metric is aggregated: which stored values feed it, and which
/// statistics it defines.
struct Plan {
    /// ADR-094: the group is the entity that holds the value, so the row is the
    /// stored value itself and nothing is aggregated.
    as_stored: bool,
    /// The stored metric whose values are aggregated.
    source: String,
    entities: Source,
    stats: Vec<Stat>,
}

/// The metrics whose values are only on macro definitions (ADR-026, ADR-029,
/// ADR-030, ADR-032). The others that also have macro values (`M_UNRESOLVED_EXPANSION_COUNT`,
/// `MACRO_TRACE_COVERAGE`) keep their file and function values at file level and
/// above (ADR-031).
/// The ratio metrics whose stored values keep their numerator and denominator
/// (ADR-040). A ratio metric without them is not aggregated: the counts are not
/// guessed from the ratio.
const RATIO_WITH_COUNTS: [&str; 10] = [
    "D_MACRO_SHARE",
    "D_CONDITION_SHARE",
    "PP_DIRECTIVE_DENSITY",
    "PP_CONDITIONAL_RATIO",
    "STATIC_FUNCTION_RATIO",
    "M_SOURCE_EXPANSION_RATIO",
    "MACRO_TRACE_COVERAGE",
    "FIXED_WIDTH_TYPE_RATIO",
    "COVERAGE_LINES",
    "COVERAGE_BRANCHES",
];

const MACRO_ONLY: [&str; 11] = [
    "M_REFERENCE_COUNT",
    "M_PARAMETER_COUNT",
    "M_EXPANSION_TOKENS",
    "M_SOURCE_EXPANSION_RATIO",
    "M_EXPANSION_DEPTH",
    "M_CONTROL_CONTRIBUTION",
    "M_STATEMENT_CONTRIBUTION",
    "M_EXPRESSION_CONTRIBUTION",
    "M_CONTINUATION_CONTRIBUTION",
    "M_SIDE_EFFECT_COUNT",
    "M_MULTIPLE_EVALUATION_COUNT",
];

/// The metrics whose values are only on struct/union definitions (ADR-054,
/// ADR-059, ADR-064).
const RECORD_ONLY: [&str; 5] = [
    "TYPE_MEMBER_COUNT",
    "TYPE_NESTING_DEPTH",
    "TYPE_POINTER_INDIRECTION_MAX",
    "TYPE_ARRAY_DIMENSION_MAX",
    "BIT_FIELD_COUNT",
];

/// The statistics of a distribution (ADR-021, ADR-040), in the order of the rows.
const DISTRIBUTION: [Stat; 7] = [
    Stat::Sum,
    Stat::Min,
    Stat::Max,
    Stat::Mean,
    Stat::Median,
    Stat::P90,
    Stat::P95,
];

fn plan(metric_id: &str, requested: &[Stat], level: GroupLevel) -> Result<Plan, Error> {
    let spec = catalog()
        .metrics
        .iter()
        .find(|metric| metric.id == metric_id)
        .ok_or_else(|| Error::UnknownMetric(metric_id.to_owned()))?;
    let unsupported = |reason: String| Error::Unsupported {
        metric_id: metric_id.to_owned(),
        reason,
    };
    // ADR-094: a metric with no way to combine its values has its rows at the
    // level of the entity that holds them: each row is the stored value.
    let as_stored = |reason: String| {
        if !holds_values(level, spec) {
            return Err(unsupported(reason));
        }
        Ok(Plan {
            as_stored: true,
            source: metric_id.to_owned(),
            // Only the file level reads this: the other levels are their entity's.
            entities: Source::File,
            stats: vec![Stat::Sum],
        })
    };
    if spec.catalog_status != CatalogStatus::Implemented {
        return Err(unsupported("it is not implemented".into()));
    }
    if level == GroupLevel::TranslationUnit {
        return translation_unit_plan(metric_id, spec, requested, unsupported);
    }
    let source = if MACRO_ONLY.contains(&metric_id) {
        Source::Macros
    } else if RECORD_ONLY.contains(&metric_id) {
        Source::Records
    } else {
        Source::Coarsest
    };
    let requested_of = |stats: &[Stat]| -> Vec<Stat> {
        stats
            .iter()
            .copied()
            .filter(|stat| requested.contains(stat))
            .collect()
    };
    match spec.aggregation_class {
        AggregationClass::UniqueSourceAdditive => Ok(Plan {
            as_stored: false,
            source: metric_id.to_owned(),
            entities: source,
            stats: vec![Stat::Sum],
        }),
        // Every statistic is over the values of the entities of the group:
        // the sum is of the per-definition values (ADR-031).
        AggregationClass::MacroDistribution => Ok(Plan {
            as_stored: false,
            source: metric_id.to_owned(),
            entities: Source::Macros,
            stats: requested_of(&DISTRIBUTION),
        }),
        // The values of the struct/union definitions of the group (ADR-054).
        AggregationClass::TypeDistribution => Ok(Plan {
            as_stored: false,
            source: metric_id.to_owned(),
            entities: Source::Records,
            stats: requested_of(&DISTRIBUTION),
        }),
        // The values of the variable definitions of the group (ADR-085).
        AggregationClass::VariableDistribution => Ok(Plan {
            as_stored: false,
            source: metric_id.to_owned(),
            entities: Source::Variables,
            stats: requested_of(&DISTRIBUTION),
        }),
        AggregationClass::FunctionDistribution => Ok(Plan {
            as_stored: false,
            source: metric_id.to_owned(),
            entities: Source::Functions,
            stats: requested_of(&DISTRIBUTION),
        }),
        // The group's ratio is recomputed from the sums of the counts, never the
        // mean of the ratios of its entities (aggregation.md §4.3). Only `ratio`.
        AggregationClass::Ratio => {
            if !RATIO_WITH_COUNTS.contains(&metric_id) {
                return as_stored("its values do not keep a numerator and a denominator".into());
            }
            Ok(Plan {
                as_stored: false,
                source: metric_id.to_owned(),
                entities: source,
                stats: vec![Stat::Ratio],
            })
        }
        // The maximum is always there (as the sum is for an additive metric);
        // the minimum when asked for.
        AggregationClass::Extrema => Ok(Plan {
            as_stored: false,
            source: metric_id.to_owned(),
            entities: source,
            stats: [Stat::Max]
                .into_iter()
                .chain(requested.contains(&Stat::Min).then_some(Stat::Min))
                .collect(),
        }),
        AggregationClass::DefinedMaxMean => {
            // Recomputed from the underlying function values (catalog §11).
            let (underlying, stat) = match metric_id {
                "S_MAX" => ("S_COMPLEXITY", Stat::Max),
                "S_AVERAGE" => ("S_COMPLEXITY", Stat::Mean),
                "MAX_FUNCTION_LOC" => ("FUNCTION_LOC", Stat::Max),
                "AVG_FUNCTION_LOC" => ("FUNCTION_LOC", Stat::Mean),
                other => return Err(unsupported(format!("no underlying metric for {other}"))),
            };
            Ok(Plan {
                as_stored: false,
                source: underlying.to_owned(),
                entities: Source::Functions,
                stats: vec![stat],
            })
        }
        // ADR-057: the graph of the modules, one value per module and profile.
        AggregationClass::GraphDerived if metric_id == module_graph::METRIC_ID => {
            if level == GroupLevel::Module {
                Ok(Plan {
                    as_stored: false,
                    source: metric_id.to_owned(),
                    entities: Source::Coarsest,
                    stats: vec![Stat::Sum],
                })
            } else {
                Err(unsupported(
                    "its graph is of modules: only --group-by module".into(),
                ))
            }
        }
        class => as_stored(format!("aggregation class {class:?}")),
    }
}

/// Whether a group of `level` is one entity whose kind stores this metric.
fn holds_values(level: GroupLevel, spec: &lcm_core::MetricSpec) -> bool {
    let entity = match level {
        GroupLevel::Function => EntityKind::Function,
        GroupLevel::Macro => EntityKind::Macro,
        GroupLevel::Record => EntityKind::Record,
        GroupLevel::Variable => EntityKind::Variable,
        GroupLevel::File => EntityKind::File,
        GroupLevel::Module
        | GroupLevel::Directory
        | GroupLevel::Repository
        | GroupLevel::TranslationUnit => return false,
    };
    spec.entity_kinds
        .as_ref()
        .is_some_and(|kinds| kinds.contains(&entity))
}

/// ADR-058: a translation-unit group holds the function values of scope E and
/// D as the unit sees them. Values of files, macro definitions and records, and
/// S, P and I metrics, have no such form yet. `PP_ACTIVE_BRANCH_COUNT` of a
/// header function counts the arms any unit selected, not the unit's own.
fn translation_unit_plan(
    metric_id: &str,
    spec: &lcm_core::MetricSpec,
    requested: &[Stat],
    unsupported: impl Fn(String) -> Error,
) -> Result<Plan, Error> {
    let of_functions = spec
        .entity_kinds
        .as_ref()
        .is_some_and(|kinds| kinds.contains(&EntityKind::Function));
    let effective = spec
        .scopes
        .iter()
        .any(|scope| matches!(scope, Scope::E | Scope::D));
    if !of_functions || !effective || metric_id == "PP_ACTIVE_BRANCH_COUNT" {
        return Err(unsupported(
            "a translation unit group holds only the E and D values of functions".into(),
        ));
    }
    let stats = match spec.aggregation_class {
        AggregationClass::UniqueSourceAdditive => vec![Stat::Sum],
        AggregationClass::FunctionDistribution => DISTRIBUTION
            .iter()
            .copied()
            .filter(|stat| requested.contains(stat))
            .collect(),
        AggregationClass::Ratio if RATIO_WITH_COUNTS.contains(&metric_id) => vec![Stat::Ratio],
        class => return Err(unsupported(format!("aggregation class {class:?}"))),
    };
    Ok(Plan {
        as_stored: false,
        source: metric_id.to_owned(),
        entities: Source::Functions,
        stats,
    })
}

impl Plan {
    fn track(&self) -> Track {
        Track {
            values: self.stats.iter().any(|stat| stat.percentile().is_some()),
            ratio: self.stats.contains(&Stat::Ratio),
            as_stored: self.as_stored,
        }
    }
}

/// What a cell keeps besides the sums every metric needs.
#[derive(Debug, Clone, Copy)]
struct Track {
    /// The measured values themselves, for the nearest-rank statistics.
    values: bool,
    /// The sums of the numerators and denominators of a ratio.
    ratio: bool,
    /// The one value of the cell itself (ADR-094).
    as_stored: bool,
}

/// Where a value lies in its file.
struct Feed<'a> {
    value: &'a MetricValue,
    /// ADR-058: the translation unit (its main file) that sees this value.
    unit: Option<&'a str>,
    /// The function (ordinal in the file, id, name) of a function value.
    function: Option<(usize, &'a str, Option<&'a str>)>,
    /// The macro definition (ordinal in the file, id, name) of a macro value.
    definition: Option<(usize, &'a str, &'a str)>,
    /// The struct/union definition (with its ordinal in the file) of a record value.
    record: Option<(usize, &'a RecordSnapshot)>,
    /// The variable definition (with its ordinal in the file) of a variable value.
    variable: Option<(usize, &'a VariableSnapshot)>,
}

impl<'a> Feed<'a> {
    /// A value of the file itself.
    fn of(value: &'a MetricValue) -> Self {
        Self {
            value,
            unit: None,
            function: None,
            definition: None,
            record: None,
            variable: None,
        }
    }
}

/// The entity a group stands for, at the levels of one entity per group.
#[derive(Clone, Default)]
struct Entity {
    function: Option<GroupFunction>,
    definition: Option<GroupMacro>,
    record: Option<GroupRecord>,
    variable: Option<GroupVariable>,
}

/// An ordered group key; the derived order is the output order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Repository,
    /// By module id (ADR-040).
    Module(String),
    Directory(String),
    File(String),
    Function(String, usize),
    Macro(String, usize),
    Record(String, usize),
    Variable(String, usize),
    /// By the unit's main file (ADR-058).
    TranslationUnit(String),
}

/// The running statistics of one (metric, group, scope, profile) cell: what the
/// ADR-021 rules need and nothing else. Values are added in snapshot order, so
/// `first_gap` is the first unavailable value of the target set.
struct Acc {
    entity: Entity,
    measured: u64,
    unknown: u64,
    not_available: u64,
    /// Values left out of the target set (`not_applicable`, `missing_build_profile`).
    excluded: u64,
    first_gap: Option<(Availability, Option<UnavailableReason>)>,
    /// Over the measured values: sum, minimum and maximum.
    sum: i64,
    min: i64,
    max: i64,
    /// Whether a measured value was not a whole number.
    not_whole: bool,
    overflow: bool,
    track: Track,
    /// ADR-094: the stored value of an `as_stored` cell, with its availability
    /// and reason.
    stored: Option<(Option<Number>, Availability, Option<UnavailableReason>)>,
    /// The measured values, when a nearest-rank statistic is asked for.
    values: Vec<i64>,
    /// A ratio's sums over the measured values; whether a measured value had no counts.
    numerator_sum: i64,
    denominator_sum: i64,
    missing_counts: bool,
}

impl Acc {
    fn new(entity: Entity, track: Track) -> Self {
        Self {
            entity,
            measured: 0,
            unknown: 0,
            not_available: 0,
            excluded: 0,
            first_gap: None,
            sum: 0,
            min: i64::MAX,
            max: i64::MIN,
            not_whole: false,
            overflow: false,
            track,
            stored: None,
            values: Vec::new(),
            numerator_sum: 0,
            denominator_sum: 0,
            missing_counts: false,
        }
    }

    /// The target set: a skipped arm (`not_applicable`) and a file the profile's
    /// database does not list (`missing_build_profile`) are not part of it.
    fn add(&mut self, value: &MetricValue) {
        if self.track.as_stored {
            self.stored = Some((
                value.value.clone(),
                value.availability,
                value.unavailable_reason,
            ));
        }
        if value.availability == Availability::NotApplicable
            || value.unavailable_reason == Some(UnavailableReason::MissingBuildProfile)
        {
            self.excluded += 1;
            return;
        }
        match value.availability {
            Availability::Available if self.track.ratio => {
                self.measured += 1;
                match (value.numerator, value.denominator) {
                    (Some(numerator), Some(denominator)) => {
                        match (
                            self.numerator_sum.checked_add(numerator),
                            self.denominator_sum.checked_add(denominator),
                        ) {
                            (Some(n), Some(d)) => {
                                self.numerator_sum = n;
                                self.denominator_sum = d;
                            }
                            _ => self.overflow = true,
                        }
                    }
                    _ => self.missing_counts = true,
                }
            }
            Availability::Available => {
                self.measured += 1;
                match value.value.as_ref().and_then(Number::as_i64) {
                    Some(n) => {
                        match self.sum.checked_add(n) {
                            Some(sum) => self.sum = sum,
                            None => self.overflow = true,
                        }
                        self.min = self.min.min(n);
                        self.max = self.max.max(n);
                        if self.track.values {
                            self.values.push(n);
                        }
                    }
                    None => self.not_whole = true,
                }
            }
            availability => {
                if availability == Availability::Unknown {
                    self.unknown += 1;
                } else {
                    self.not_available += 1;
                }
                self.first_gap
                    .get_or_insert((availability, value.unavailable_reason));
            }
        }
    }

    fn set_is_empty(&self) -> bool {
        self.measured + self.unknown + self.not_available == 0
    }
}

/// Whether the rows of `level` are final one file after the other (function,
/// macro and file groups lie inside one file), or only once every file has been added
/// (a directory or the repository collects the values of many files).
pub fn rows_finish_per_file(level: GroupLevel) -> bool {
    matches!(
        level,
        GroupLevel::Function
            | GroupLevel::Macro
            | GroupLevel::Record
            | GroupLevel::Variable
            | GroupLevel::File
    )
}

/// Aggregates one metric over the files of a snapshot, which are added one at a
/// time. [`Aggregator::for_request`] makes one per requested metric.
///
/// Rows come out in the order of their groups. At function and file level that
/// is the order the files were added (the caller adds them in path order) and,
/// inside a file, the order of the functions; at directory level it is the path
/// order of the directories. Within a group the rows follow scope and profile.
pub struct Aggregator {
    level: GroupLevel,
    worst_profile: bool,
    profiles: Vec<String>,
    metric_id: String,
    plan: Plan,
    cells: BTreeMap<(Key, usize, usize), Acc>,
    scopes: BTreeMap<usize, Scope>,
    modules: Option<Arc<BTreeMap<String, String>>>,
    /// The metric is valued on the graph of the modules (ADR-057), not on the values of the files.
    graph: Option<ModuleGraph>,
}

impl Aggregator {
    /// Validates the metrics of `request` against the catalog; one aggregator
    /// for each, in the order of the request.
    pub fn for_request(
        request: &Request,
        profiles: &[ProfileSnapshot],
    ) -> Result<Vec<Self>, Error> {
        request
            .metrics
            .iter()
            .map(|metric_id| {
                // ADR-058: without a build profile there is no translation unit.
                if request.level == GroupLevel::TranslationUnit && profiles.is_empty() {
                    catalog()
                        .metrics
                        .iter()
                        .find(|metric| &metric.id == metric_id)
                        .ok_or_else(|| Error::UnknownMetric(metric_id.clone()))?;
                    return Err(Error::Unsupported {
                        metric_id: metric_id.clone(),
                        reason: "the snapshot has no build profile, so no translation unit".into(),
                    });
                }
                Ok(Self {
                    level: request.level,
                    worst_profile: request.worst_profile,
                    profiles: profiles
                        .iter()
                        .map(|profile| profile.build_profile_id.clone())
                        .collect(),
                    metric_id: metric_id.clone(),
                    plan: plan(metric_id, &request.stats, request.level)?,
                    cells: BTreeMap::new(),
                    scopes: BTreeMap::new(),
                    modules: request.modules.clone(),
                    graph: (metric_id == module_graph::METRIC_ID)
                        .then(|| ModuleGraph::new(request.modules.clone(), profiles.len())),
                })
            })
            .collect()
    }

    /// The statistics of this metric's rows (besides `entity_count`): the requested
    /// ones its class has, or the ones it always gives (ADR-021, ADR-040).
    pub fn stat_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.plan.stats.iter().map(|stat| stat.name())
    }

    /// The profiles with a unit that could not be analyzed at all (ADR-091):
    /// their module graphs may miss an edge.
    pub fn set_incomplete_profiles(&mut self, profiles: &std::collections::BTreeSet<&str>) {
        let Some(graph) = &mut self.graph else {
            return;
        };
        for (number, profile) in self.profiles.iter().enumerate() {
            if profiles.contains(profile.as_str()) {
                graph.lost_unit(number);
            }
        }
    }

    /// Adds one file's values to the running statistics.
    pub fn add_file(&mut self, file: &FileSnapshot) -> Result<(), Error> {
        if let Some(graph) = &mut self.graph {
            return graph.add_file(file, &self.profiles);
        }
        for feed in feeds(file, self.level, &self.plan) {
            let scope = feed.value.scope;
            let profile = match &feed.value.build_profile_id {
                None => 0,
                Some(id) => {
                    1 + self
                        .profiles
                        .iter()
                        .position(|profile| profile == id)
                        .ok_or_else(|| {
                            Error::Corrupt(format!(
                                "{} names the unknown profile {id}",
                                self.metric_id
                            ))
                        })?
                }
            };
            self.scopes.insert(scope as usize, scope);
            let track = self.plan.track();
            for (key, entity) in keys(self.level, file, &feed, self.modules.as_deref()) {
                self.cells
                    .entry((key, scope as usize, profile))
                    .or_insert_with(|| Acc::new(entity, track))
                    .add(feed.value);
            }
        }
        Ok(())
    }

    /// The rows no later file can change, taken out of the aggregator: at
    /// function and file level every row of the files added so far, at the other
    /// levels none ([`rows_finish_per_file`]).
    pub fn finished_rows(&mut self) -> Result<Vec<ReportRow>, Error> {
        if rows_finish_per_file(self.level) {
            self.take_rows()
        } else {
            Ok(Vec::new())
        }
    }

    /// The rows not taken yet, once every file has been added.
    pub fn finish(&mut self) -> Result<Vec<ReportRow>, Error> {
        self.take_rows()
    }

    /// One row per (group, scope, profile) held, with `--worst-profile` attached.
    /// Every profile row of a group is held together, so the worst profile is
    /// known whenever the rows are taken.
    fn take_rows(&mut self) -> Result<Vec<ReportRow>, Error> {
        if let Some(graph) = &mut self.graph {
            let mut rows = graph.take_rows(&self.metric_id, &self.profiles);
            if self.worst_profile {
                attach_worst_profiles(&mut rows, &self.metric_id, &self.plan);
            }
            return Ok(rows);
        }
        let cells = std::mem::take(&mut self.cells);
        let mut rows = cells
            .iter()
            .map(|((key, scope, profile), acc)| {
                row(
                    self.level,
                    &self.metric_id,
                    &self.plan,
                    key,
                    self.scopes[scope],
                    (*profile > 0).then(|| self.profiles[profile - 1].clone()),
                    acc,
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        if self.worst_profile {
            attach_worst_profiles(&mut rows, &self.metric_id, &self.plan);
        }
        Ok(rows)
    }
}

/// The values of one file that feed a metric at a level, in snapshot order.
fn feeds<'a>(file: &'a FileSnapshot, level: GroupLevel, plan: &Plan) -> Vec<Feed<'a>> {
    let functions = |feeds: &mut Vec<Feed<'a>>| {
        for (ordinal, function) in file.functions.iter().enumerate() {
            for value in &function.values {
                if value.metric_id == plan.source && value.entity_kind == EntityKind::Function {
                    feeds.push(Feed {
                        function: Some((ordinal, function.id.as_str(), function.name.as_deref())),
                        ..Feed::of(value)
                    });
                }
            }
        }
    };
    let macros = |feeds: &mut Vec<Feed<'a>>| {
        for (ordinal, definition) in file.macros.iter().enumerate() {
            for value in &definition.values {
                if value.metric_id == plan.source && value.entity_kind == EntityKind::Macro {
                    feeds.push(Feed {
                        definition: Some((
                            ordinal,
                            definition.id.as_str(),
                            definition.name.as_str(),
                        )),
                        ..Feed::of(value)
                    });
                }
            }
        }
    };
    let records = |feeds: &mut Vec<Feed<'a>>| {
        for (ordinal, record) in file.records.iter().enumerate() {
            for value in &record.values {
                if value.metric_id == plan.source && value.entity_kind == EntityKind::Record {
                    feeds.push(Feed {
                        record: Some((ordinal, record)),
                        ..Feed::of(value)
                    });
                }
            }
        }
    };
    let variables = |feeds: &mut Vec<Feed<'a>>| {
        for (ordinal, variable) in file.variables.iter().enumerate() {
            for value in &variable.values {
                if value.metric_id == plan.source && value.entity_kind == EntityKind::Variable {
                    feeds.push(Feed {
                        variable: Some((ordinal, variable)),
                        ..Feed::of(value)
                    });
                }
            }
        }
    };
    let mut feeds = Vec::new();
    match level {
        GroupLevel::TranslationUnit => translation_unit_feeds(file, plan, &mut feeds),
        GroupLevel::Function => functions(&mut feeds),
        GroupLevel::Macro => macros(&mut feeds),
        GroupLevel::Record => records(&mut feeds),
        GroupLevel::Variable => variables(&mut feeds),
        GroupLevel::File | GroupLevel::Module | GroupLevel::Directory | GroupLevel::Repository => {
            match plan.entities {
                Source::File => feeds.extend(
                    file.values
                        .iter()
                        .filter(|value| {
                            value.metric_id == plan.source && value.entity_kind == EntityKind::File
                        })
                        .map(Feed::of),
                ),
                Source::Functions => functions(&mut feeds),
                Source::Macros => macros(&mut feeds),
                Source::Records => records(&mut feeds),
                Source::Variables => variables(&mut feeds),
                // The file's own values, else its functions' (ADR-021): never both.
                Source::Coarsest => {
                    for value in &file.values {
                        if value.metric_id == plan.source {
                            feeds.push(Feed::of(value));
                        }
                    }
                    if feeds.is_empty() {
                        functions(&mut feeds);
                    }
                }
            }
        }
    }
    feeds
}

/// ADR-058: each function value of a profile once for every unit that compiled
/// the function in that profile: the unit's own value where the units give
/// different values, otherwise the function's. A function no unit compiled is
/// in no group.
fn translation_unit_feeds<'a>(file: &'a FileSnapshot, plan: &Plan, feeds: &mut Vec<Feed<'a>>) {
    for function in &file.functions {
        for value in &function.values {
            if value.metric_id != plan.source || value.entity_kind != EntityKind::Function {
                continue;
            }
            let Some(profile) = &value.build_profile_id else {
                continue;
            };
            let Some(compiled) = function
                .translation_units
                .iter()
                .find(|units| &units.build_profile_id == profile)
            else {
                continue;
            };
            for (position, unit) in compiled.translation_units.iter().enumerate() {
                let seen = compiled
                    .translation_unit_values
                    .as_ref()
                    .and_then(|values| values.get(position))
                    .and_then(|own| {
                        own.values.iter().find(|own| {
                            own.metric_id == value.metric_id && own.scope == value.scope
                        })
                    })
                    .unwrap_or(value);
                feeds.push(Feed {
                    unit: Some(unit),
                    ..Feed::of(seen)
                });
            }
        }
    }
}

/// The groups a value belongs to at a level, each with the entity it stands
/// for. A value belongs to no group of a finer level than its own entity (a
/// file's value is in no function group).
fn keys(
    level: GroupLevel,
    file: &FileSnapshot,
    feed: &Feed,
    modules: Option<&BTreeMap<String, String>>,
) -> Vec<(Key, Entity)> {
    let path = &file.path;
    let whole = |key: Key| (key, Entity::default());
    match level {
        GroupLevel::Function => feed
            .function
            .map(|(ordinal, id, name)| {
                let function = Some(GroupFunction {
                    id: id.to_owned(),
                    name: name.map(str::to_owned),
                });
                let entity = Entity {
                    function,
                    ..Entity::default()
                };
                (Key::Function(path.clone(), ordinal), entity)
            })
            .into_iter()
            .collect(),
        GroupLevel::Macro => feed
            .definition
            .map(|(ordinal, id, name)| {
                let definition = Some(GroupMacro {
                    id: id.to_owned(),
                    name: name.to_owned(),
                });
                let entity = Entity {
                    definition,
                    ..Entity::default()
                };
                (Key::Macro(path.clone(), ordinal), entity)
            })
            .into_iter()
            .collect(),
        GroupLevel::Record => feed
            .record
            .map(|(ordinal, record)| {
                let record = Some(GroupRecord {
                    id: record.id.clone(),
                    name: record.name.clone(),
                    aliases: record.aliases.clone(),
                });
                let entity = Entity {
                    record,
                    ..Entity::default()
                };
                (Key::Record(path.clone(), ordinal), entity)
            })
            .into_iter()
            .collect(),
        GroupLevel::Variable => feed
            .variable
            .map(|(ordinal, variable)| {
                let variable = Some(GroupVariable {
                    id: variable.id.clone(),
                    name: variable.name.clone(),
                });
                let entity = Entity {
                    variable,
                    ..Entity::default()
                };
                (Key::Variable(path.clone(), ordinal), entity)
            })
            .into_iter()
            .collect(),
        GroupLevel::File => vec![whole(Key::File(path.clone()))],
        // A file of no module is in no group (ADR-040).
        GroupLevel::Module => modules
            .and_then(|modules| modules.get(path))
            .map(|module| whole(Key::Module(module.clone())))
            .into_iter()
            .collect(),
        GroupLevel::Directory => {
            // Every directory above the file, the root last ("." ).
            let mut directories = Vec::new();
            let mut rest = path.as_str();
            while let Some((parent, _)) = rest.rsplit_once('/') {
                directories.push(whole(Key::Directory(parent.to_owned())));
                rest = parent;
            }
            directories.push(whole(Key::Directory(".".to_owned())));
            directories
        }
        GroupLevel::Repository => vec![whole(Key::Repository)],
        GroupLevel::TranslationUnit => feed
            .unit
            .map(|unit| whole(Key::TranslationUnit(unit.to_owned())))
            .into_iter()
            .collect(),
    }
}

fn row(
    level: GroupLevel,
    metric_id: &str,
    plan: &Plan,
    key: &Key,
    scope: Scope,
    build_profile_id: Option<String>,
    acc: &Acc,
) -> Result<ReportRow, Error> {
    let group = Group {
        entity: level,
        path: match key {
            Key::Repository | Key::Module(_) => None,
            Key::Directory(path)
            | Key::File(path)
            | Key::Function(path, _)
            | Key::Macro(path, _)
            | Key::Record(path, _)
            | Key::Variable(path, _)
            | Key::TranslationUnit(path) => Some(path.clone()),
        },
        module: match key {
            Key::Module(module) => Some(module.clone()),
            _ => None,
        },
        function: acc.entity.function.clone(),
        macro_definition: acc.entity.definition.clone(),
        record: acc.entity.record.clone(),
        variable: acc.entity.variable.clone(),
        scope,
        build_profile_id,
    };
    let evidence = Evidence {
        measured_count: acc.measured,
        unknown_count: acc.unknown,
        not_available_count: acc.not_available,
        excluded_count: acc.excluded,
        numerator_sum: acc.track.ratio.then_some(acc.numerator_sum),
        denominator_sum: acc.track.ratio.then_some(acc.denominator_sum),
        cycle_modules: None,
        edges: None,
    };
    let mut stats: BTreeMap<String, Option<Number>> = plan
        .stats
        .iter()
        .map(|stat| (stat.name().to_owned(), None))
        .collect();
    stats.insert("entity_count".to_owned(), None);

    let (availability, unavailable_reason) =
        if let Some((value, availability, reason)) = &acc.stored {
            if acc.overflow {
                return Err(Error::Corrupt(format!("{metric_id}: the sum overflows")));
            }
            if let Some(value) = value {
                stats.insert(Stat::Sum.name().to_owned(), Some(value.clone()));
                stats.insert("entity_count".to_owned(), Some(Number::from(1)));
            }
            (*availability, *reason)
        } else if acc.set_is_empty() {
            // Nothing to aggregate: null, never 0 (aggregation.md §4.2).
            (
                Availability::NotApplicable,
                Some(UnavailableReason::NotApplicable),
            )
        } else if let Some((availability, reason)) = acc.first_gap {
            // Never a statistic over the measured part only: the first gap decides.
            (availability, reason)
        } else {
            if acc.not_whole {
                return Err(Error::Corrupt(format!(
                    "{metric_id}: a value is not a whole number"
                )));
            }
            if acc.missing_counts {
                return Err(Error::Corrupt(format!(
                    "{metric_id}: a value has no numerator and denominator"
                )));
            }
            if acc.overflow {
                return Err(Error::Corrupt(format!("{metric_id}: the sum overflows")));
            }
            if acc.track.ratio && acc.denominator_sum == 0 {
                // No denominator: null, never 0 (aggregation.md §4.3).
                (
                    Availability::NotApplicable,
                    Some(UnavailableReason::NotApplicable),
                )
            } else {
                let mut sorted = acc.values.clone();
                sorted.sort_unstable();
                for stat in &plan.stats {
                    let value = match stat {
                        Stat::Sum => Number::from(acc.sum),
                        Stat::Min => Number::from(acc.min),
                        Stat::Max => Number::from(acc.max),
                        Stat::Mean => Number::from_f64(acc.sum as f64 / acc.measured as f64)
                            .expect("a finite mean"),
                        Stat::Ratio => {
                            Number::from_f64(acc.numerator_sum as f64 / acc.denominator_sum as f64)
                                .expect("a finite ratio")
                        }
                        percentile => Number::from(nearest_rank(
                            &sorted,
                            percentile.percentile().expect("a nearest-rank statistic"),
                        )),
                    };
                    stats.insert(stat.name().to_owned(), Some(value));
                }
                stats.insert("entity_count".to_owned(), Some(Number::from(acc.measured)));
                (Availability::Available, None)
            }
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
    // The rows of one group (path, function or macro, scope) that differ by profile.
    type GroupId = (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        usize,
    );
    let mut groups: BTreeMap<GroupId, Vec<usize>> = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        if row.group.build_profile_id.is_some() {
            let id = (
                row.group.path.clone(),
                row.group.module.clone(),
                row.group.function.as_ref().map(|f| f.id.clone()),
                row.group.macro_definition.as_ref().map(|m| m.id.clone()),
                row.group.record.as_ref().map(|r| r.id.clone()),
                row.group.variable.as_ref().map(|v| v.id.clone()),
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
