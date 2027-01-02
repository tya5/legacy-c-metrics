use std::collections::BTreeMap;
use std::sync::Arc;

use lcm_core::{
    AggregationClass, AnalysisStatus, Availability, CatalogStatus, EntityKind, FileSnapshot,
    FunctionOrigin, FunctionSnapshot, GroupLevel, IncludeRecord, IncludeTargetKind, MetricValue,
    ProfileSnapshot, RecordKind, RecordSnapshot, ReportRow, Scope, Snapshot, SourceRange, ToolInfo,
    UnavailableReason, catalog,
};

use super::{Aggregator, Error, Request, Stat};

/// The files of `snapshot` streamed through an [`Aggregator`], as `lcm report` does.
fn aggregate(snapshot: &Snapshot, request: &Request) -> Result<Vec<ReportRow>, Error> {
    let mut rows = Vec::new();
    for mut aggregator in Aggregator::for_request(request, &snapshot.profiles)? {
        for file in &snapshot.files {
            aggregator.add_file(file)?;
            rows.extend(aggregator.finished_rows()?);
        }
        rows.extend(aggregator.finish()?);
    }
    Ok(rows)
}

type Cell = (Option<i64>, Availability, Option<UnavailableReason>);

fn known(n: i64) -> Cell {
    (Some(n), Availability::Available, None)
}

fn gap(availability: Availability, reason: UnavailableReason) -> Cell {
    (None, availability, Some(reason))
}

/// One file holding one function whose E_COMPLEXITY is `cells` (one per profile a, b).
fn snapshot(cells: [Cell; 2]) -> Snapshot {
    let values = ["a", "b"]
        .into_iter()
        .zip(cells)
        .map(|(profile, (value, availability, reason))| MetricValue {
            metric_id: "E_COMPLEXITY".into(),
            scope: Scope::E,
            entity_kind: EntityKind::Function,
            entity_id: "f".into(),
            build_profile_id: Some(profile.into()),
            value: value.map(Into::into),
            numerator: None,
            denominator: None,
            formula_version: "LCM-BC-v1".into(),
            availability,
            unavailable_reason: reason,
            estimated: false,
            measured: false,
            evidence_inputs: Vec::new(),
        })
        .collect();
    Snapshot {
        snapshot_id: None,
        snapshot_schema_version: Snapshot::SCHEMA_VERSION,
        tool: ToolInfo {
            lcm_version: "0".into(),
            engine_abi_version: 1,
            clang_version: "18".into(),
        },
        config: None,
        excluded_file_count: 0,
        cache: None,
        profiles: ["a", "b"]
            .into_iter()
            .map(|id| ProfileSnapshot {
                build_profile_id: id.into(),
                compile_commands: format!("{id}.json"),
                entry_count: 1,
            })
            .collect(),
        evidence_inputs: Vec::new(),
        artifacts: Vec::new(),
        files: vec![FileSnapshot {
            path: "x.c".into(),
            input_hash: "sha256:x".into(),
            analysis_status: AnalysisStatus::Complete,
            profiles: vec![],
            values: vec![],
            functions: vec![FunctionSnapshot {
                accesses: Vec::new(),
                isr_evidence: Vec::new(),
                translation_units: Vec::new(),
                calls: Vec::new(),
                id: "f".into(),
                name: Some("f".into()),
                arm_names: None,

                effective_name: None,
                origin: FunctionOrigin::Source,
                source_range: SourceRange {
                    start: [1, 1],
                    end: [2, 1],
                },
                values,
                written_sha256: None,
                compiled: Vec::new(),
            }],
            macros: vec![],
            records: vec![],
            includes: vec![],
            variables: Vec::new(),
            symbol_references: Vec::new(),
            variable_references: Vec::new(),
            variable_declarations: Vec::new(),
            enums: Vec::new(),
            uncompiled: Vec::new(),
            findings: Vec::new(),
            findings_availability: Vec::new(),
            outside: Vec::new(),
        }],
    }
}

fn request(metric: &str) -> Request {
    Request {
        level: GroupLevel::Repository,
        metrics: vec![metric.into()],
        stats: vec![Stat::Sum, Stat::Max],
        worst_profile: true,
        modules: None,
    }
}

/// ADR-021 `--worst-profile`: the profile with the greatest value; the earlier
/// profile on a tie; unavailable when a profile of the group has no value for the
/// statistic (the first such profile gives the state); a profile with an empty set
/// does not take part.
#[test]
fn worst_profile_takes_the_greatest_value_the_earlier_on_a_tie() {
    let worst = |cells: [Cell; 2]| {
        let rows = aggregate(&snapshot(cells), &request("E_COMPLEXITY")).unwrap();
        assert_eq!(rows.len(), 2, "one row per profile");
        let worst = rows[0].worst_profile.clone().unwrap();
        assert_eq!(worst, rows[1].worst_profile.clone().unwrap());
        worst
    };
    let cases = [
        ("tie", [known(5), known(5)], Some("a"), Some(5)),
        ("later is larger", [known(3), known(7)], Some("b"), Some(7)),
        (
            "unavailable decides",
            [
                known(9),
                gap(Availability::Unknown, UnavailableReason::UnmatchedFunction),
            ],
            Some("b"),
            None,
        ),
        (
            "an empty set does not take part",
            [
                gap(
                    Availability::NotApplicable,
                    UnavailableReason::NotApplicable,
                ),
                known(2),
            ],
            Some("b"),
            Some(2),
        ),
    ];
    for (name, cells, profile, value) in cases {
        for entry in worst(cells) {
            assert_eq!(
                entry.build_profile_id.as_deref(),
                profile,
                "{name}: {}",
                entry.stat
            );
            assert_eq!(
                entry.value.as_ref().and_then(|v| v.as_i64()),
                value,
                "{name}: {}",
                entry.stat
            );
            assert_eq!(
                entry.availability == Availability::Available,
                value.is_some(),
                "{name}"
            );
        }
    }
}

/// ADR-021 対象集合: `not_applicable`と`missing_build_profile`は外し、その件数は
/// `excluded_count`に出す。空集合はnull（not_applicable）。G1の分類以外は未対応。
#[test]
fn excluded_values_are_counted_and_unsupported_metrics_are_refused() {
    let rows = aggregate(
        &snapshot([
            gap(
                Availability::NotAvailable,
                UnavailableReason::MissingBuildProfile,
            ),
            gap(
                Availability::NotApplicable,
                UnavailableReason::NotApplicable,
            ),
        ]),
        &request("E_COMPLEXITY"),
    )
    .unwrap();
    for row in &rows {
        assert_eq!(row.availability, Availability::NotApplicable);
        assert_eq!(row.stats["sum"], None);
        assert_eq!(
            (row.evidence.measured_count, row.evidence.excluded_count),
            (0, 1)
        );
    }
    let refused =
        |metric: &str| aggregate(&snapshot([known(1), known(1)]), &request(metric)).unwrap_err();
    // A metric that is not implemented has nothing to recompute from.
    assert!(matches!(
        refused("STACK_ALLOCATION_MEASURED"),
        Error::Unsupported { .. }
    ));
    // ADR-094: E_MAX has no way to combine its values; the repository is coarser
    // than the function that holds it.
    assert!(matches!(refused("E_MAX"), Error::Unsupported { .. }));
    assert_eq!(refused("NO_SUCH"), Error::UnknownMetric("NO_SUCH".into()));
}

fn value(metric: &str, scope: Scope, kind: EntityKind, entity_id: &str, n: i64) -> MetricValue {
    MetricValue {
        metric_id: metric.into(),
        scope,
        entity_kind: kind,
        entity_id: entity_id.into(),
        build_profile_id: None,
        value: Some(n.into()),
        numerator: None,
        denominator: None,
        formula_version: "LCM-BC-v1".into(),
        availability: Availability::Available,
        unavailable_reason: None,
        estimated: false,
        measured: false,
        evidence_inputs: Vec::new(),
    }
}

/// The files `(path, function values)`; every value is that function's `metric`.
fn files(metric: &str, scope: Scope, files: &[(&str, Vec<MetricValue>)]) -> Snapshot {
    let mut snapshot = snapshot([known(1), known(1)]);
    snapshot.files = files
        .iter()
        .map(|(path, values)| {
            let mut file = snapshot_file(path);
            file.functions = values
                .iter()
                .enumerate()
                .map(|(at, value)| {
                    assert_eq!((value.metric_id.as_str(), value.scope), (metric, scope));
                    FunctionSnapshot {
                        accesses: Vec::new(),
                        isr_evidence: Vec::new(),
                        translation_units: Vec::new(),
                        calls: Vec::new(),
                        id: format!("{path}:{at}"),
                        name: Some(format!("f{at}")),
                        arm_names: None,

                        effective_name: None,
                        origin: FunctionOrigin::Source,
                        source_range: SourceRange {
                            start: [1, 1],
                            end: [2, 1],
                        },
                        values: vec![value.clone()],
                        written_sha256: None,
                        compiled: Vec::new(),
                    }
                })
                .collect();
            file
        })
        .collect();
    snapshot
}

fn snapshot_file(path: &str) -> FileSnapshot {
    let mut file = snapshot([known(1), known(1)]).files.remove(0);
    file.path = path.into();
    file.functions.clear();
    file
}

fn complexities(values: &[i64]) -> Snapshot {
    let values: Vec<_> = values
        .iter()
        .map(|&n| value("S_COMPLEXITY", Scope::S, EntityKind::Function, "f", n))
        .collect();
    files("S_COMPLEXITY", Scope::S, &[("x.c", values)])
}

fn stat(row: &ReportRow, name: &str) -> Option<i64> {
    row.stats[name].as_ref().and_then(|n| n.as_i64())
}

/// 契約: ADR-040、集計仕様 §4.2。`median`・`p90`・`p95`は昇順に並べた対象集合の最近順位
/// （`pN`は順位`ceil(N/100 × n)`、`median`は順位`ceil(n/2)`）の値で、実在する値の一つ。補間しない。
/// n=5（同値あり）、n=10（同値の途中に順位が来る）、n=1、n=2。
#[test]
fn nearest_rank_statistics_pick_an_existing_value() {
    // (values in the order stored, median, p90, p95), derived by hand:
    // n=5, sorted 1 3 3 7 9: ranks 3, 5, 5.
    // n=10, sorted 2 2 4 5 5 5 8 8 10 20: ranks 5, 9, 10.
    // n=1: rank 1 for all; n=2, sorted 4 6: ranks 1, 2, 2.
    let cases: [(&[i64], i64, i64, i64); 4] = [
        (&[9, 3, 1, 7, 3], 3, 9, 9),
        (&[8, 2, 5, 20, 5, 4, 10, 2, 5, 8], 5, 10, 20),
        (&[6], 6, 6, 6),
        (&[6, 4], 4, 6, 6),
    ];
    for (values, median, p90, p95) in cases {
        let rows = aggregate(
            &complexities(values),
            &Request {
                level: GroupLevel::Repository,
                metrics: vec!["S_COMPLEXITY".into()],
                stats: vec![Stat::Median, Stat::P90, Stat::P95, Stat::Sum],
                worst_profile: false,
                modules: None,
            },
        )
        .unwrap();
        assert_eq!(rows.len(), 1, "{values:?}");
        let row = &rows[0];
        assert_eq!(
            (
                stat(row, "median"),
                stat(row, "p90"),
                stat(row, "p95"),
                stat(row, "sum")
            ),
            (
                Some(median),
                Some(p90),
                Some(p95),
                Some(values.iter().sum())
            ),
            "{values:?}"
        );
    }
}

/// 契約: ADR-040。ratioの指標は`sum(分子)/sum(分母)`で、子の比率の平均ではない
/// （集計仕様 §12: `1/2`と`1/8`は`2/10 = 0.2`で、平均`0.3125`ではない）。`--stats`の指定にかかわらず
/// `ratio`だけを出し、`evidence`に分子・分母の和を加える。分母がない集合はnull（not_applicable）。
/// 分子・分母を持たない値と、未実装の比率の指標は集計しない。
#[test]
fn a_ratio_is_recomputed_from_the_sums_of_its_counts() {
    let coverage = |numerator: i64, denominator: i64| MetricValue {
        value: Some(serde_json::Number::from_f64(numerator as f64 / denominator as f64).unwrap()),
        numerator: Some(numerator),
        denominator: Some(denominator),
        ..value(
            "MACRO_TRACE_COVERAGE",
            Scope::E,
            EntityKind::Function,
            "f",
            0,
        )
    };
    let group = |values: Vec<MetricValue>, level: GroupLevel| {
        aggregate(
            &files("MACRO_TRACE_COVERAGE", Scope::E, &[("x.c", values)]),
            &Request {
                level,
                metrics: vec!["MACRO_TRACE_COVERAGE".into()],
                stats: vec![Stat::Sum, Stat::Max],
                worst_profile: false,
                modules: None,
            },
        )
    };
    let rows = group(vec![coverage(1, 2), coverage(1, 8)], GroupLevel::File).unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.availability, Availability::Available);
    assert_eq!(
        row.stats.keys().map(String::as_str).collect::<Vec<_>>(),
        ["entity_count", "ratio"]
    );
    assert_eq!(row.stats["ratio"].as_ref().unwrap().as_f64(), Some(0.2));
    assert_eq!(stat(row, "entity_count"), Some(2));
    assert_eq!(
        (row.evidence.numerator_sum, row.evidence.denominator_sum),
        (Some(2), Some(10))
    );

    // A function without a denominator is `not_applicable`: out of the set, so the
    // group still has its ratio from the others; alone, it has none.
    let none = MetricValue {
        value: None,
        numerator: None,
        denominator: None,
        availability: Availability::NotApplicable,
        unavailable_reason: Some(UnavailableReason::NotApplicable),
        ..coverage(0, 1)
    };
    let rows = group(vec![coverage(3, 4), none.clone()], GroupLevel::File).unwrap();
    assert_eq!(
        rows[0].stats["ratio"].as_ref().unwrap().as_f64(),
        Some(0.75)
    );
    assert_eq!(rows[0].evidence.excluded_count, 1);
    let rows = group(vec![none], GroupLevel::File).unwrap();
    assert_eq!(rows[0].availability, Availability::NotApplicable);
    assert_eq!(rows[0].stats["ratio"], None);
    assert_eq!(
        (
            rows[0].evidence.numerator_sum,
            rows[0].evidence.denominator_sum
        ),
        (Some(0), Some(0))
    );
    // Measured values whose denominators add up to 0 have no ratio either.
    let zero = MetricValue {
        value: Some(0.into()),
        numerator: Some(0),
        denominator: Some(0),
        ..coverage(1, 2)
    };
    let rows = group(vec![zero], GroupLevel::File);
    assert!(matches!(&rows, Ok(rows) if rows[0].availability == Availability::NotApplicable));

    // A measured value without its counts is an inconsistent snapshot.
    let bare = MetricValue {
        numerator: None,
        denominator: None,
        ..coverage(1, 2)
    };
    assert!(matches!(
        group(vec![bare], GroupLevel::File),
        Err(Error::Corrupt(_))
    ));
}

/// 契約: ADR-040。比率の指標のうち値が分子・分母を持つものだけを集計する。実装済みの比率の指標が
/// 増えたら、ここで分子・分母を持つかを決める。
#[test]
fn every_implemented_ratio_metric_keeps_its_counts() {
    let implemented: Vec<&str> = catalog()
        .metrics
        .iter()
        .filter(|metric| {
            metric.aggregation_class == AggregationClass::Ratio
                && metric.catalog_status == CatalogStatus::Implemented
        })
        .map(|metric| metric.id.as_str())
        .collect();
    assert_eq!(
        implemented,
        [
            "D_MACRO_SHARE",
            "D_CONDITION_SHARE",
            "PP_DIRECTIVE_DENSITY",
            "M_SOURCE_EXPANSION_RATIO",
            "MACRO_TRACE_COVERAGE",
            "PP_CONDITIONAL_RATIO",
            "STATIC_FUNCTION_RATIO",
            "FIXED_WIDTH_TYPE_RATIO",
            "COVERAGE_LINES",
            "COVERAGE_BRANCHES"
        ]
    );
}

/// 契約: ADR-040。モジュールのグループは、どれか一つのモジュールに割り当てたファイルの値だけを
/// 集め（ディレクトリと同じ規則）、どのモジュールにも割り当てないファイルの値はどのグループにも入れない。
/// 行はモジュールIDの順で、`group.path`はnull。
#[test]
fn a_module_collects_the_values_of_its_files_and_unassigned_files_are_in_no_group() {
    let values = |ns: &[i64]| -> Vec<MetricValue> {
        ns.iter()
            .map(|&n| value("S_COMPLEXITY", Scope::S, EntityKind::Function, "f", n))
            .collect()
    };
    let snapshot = files(
        "S_COMPLEXITY",
        Scope::S,
        &[
            ("a/x.c", values(&[1, 4])),
            ("a/y.c", values(&[9])),
            ("b/z.c", values(&[2])),
            ("c/w.c", values(&[100])),
        ],
    );
    let modules: BTreeMap<String, String> = [("a/x.c", "hal"), ("a/y.c", "hal"), ("b/z.c", "boot")]
        .into_iter()
        .map(|(path, module)| (path.to_owned(), module.to_owned()))
        .collect();
    let rows = aggregate(
        &snapshot,
        &Request {
            level: GroupLevel::Module,
            metrics: vec!["S_COMPLEXITY".into()],
            stats: vec![Stat::Sum, Stat::Max],
            worst_profile: false,
            modules: Some(Arc::new(modules)),
        },
    )
    .unwrap();
    let short: Vec<_> = rows
        .iter()
        .map(|row| {
            (
                row.group.module.as_deref(),
                row.group.path.as_deref(),
                stat(row, "sum"),
                stat(row, "max"),
                stat(row, "entity_count"),
            )
        })
        .collect();
    assert_eq!(
        short,
        [
            (Some("boot"), None, Some(2), Some(2), Some(1)),
            (Some("hal"), None, Some(14), Some(9), Some(3)),
        ]
    );
}

/// A file of the profiles a and b whose `FUNCTION_COUNT` in E is known, with the
/// `#include` edges `(profile, target)`.
fn including(path: &str, includes: &[(&str, &str)]) -> FileSnapshot {
    let mut file = snapshot_file(path);
    for profile in ["a", "b"] {
        let mut count = value("FUNCTION_COUNT", Scope::E, EntityKind::File, path, 1);
        count.build_profile_id = Some(profile.into());
        file.values.push(count);
    }
    file.includes = includes
        .iter()
        .map(|(profile, target)| IncludeRecord {
            build_profile_id: (*profile).into(),
            position: [1, 1],
            target: (*target).into(),
            target_kind: IncludeTargetKind::File,
        })
        .collect();
    file
}

/// ADR-057 with `--worst-profile`: each module's worst profile is its own greatest value, never
/// another module's. Profile a has the cycle m, n (1 each) and profile b the cycle k, l, o (2 each).
#[test]
fn the_worst_profile_of_a_module_is_its_own() {
    let mut snapshot = snapshot([known(1), known(1)]);
    snapshot.files = vec![
        including("m/f.c", &[("a", "n/g.c")]),
        including("n/g.c", &[("a", "m/f.c")]),
        including("k/h.c", &[("b", "l/i.c")]),
        including("l/i.c", &[("b", "o/j.c")]),
        including("o/j.c", &[("b", "k/h.c")]),
    ];
    let modules: BTreeMap<String, String> = [
        ("m/f.c", "m"),
        ("n/g.c", "n"),
        ("k/h.c", "k"),
        ("l/i.c", "l"),
        ("o/j.c", "o"),
    ]
    .into_iter()
    .map(|(path, module)| (path.to_owned(), module.to_owned()))
    .collect();
    let rows = aggregate(
        &snapshot,
        &Request {
            level: GroupLevel::Module,
            metrics: vec!["CIRCULAR_DEPENDENCY_COUNT".into()],
            stats: Vec::new(),
            worst_profile: true,
            modules: Some(Arc::new(modules)),
        },
    )
    .unwrap();
    let short: Vec<_> = rows
        .iter()
        .map(|row| {
            let worst = &row.worst_profile.as_ref().unwrap()[0];
            (
                row.group.module.as_deref().unwrap(),
                row.group.build_profile_id.as_deref().unwrap(),
                stat(row, "sum").unwrap(),
                worst.value.as_ref().and_then(|n| n.as_i64()).unwrap(),
                worst.build_profile_id.as_deref().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        short,
        [
            ("k", "a", 0, 2, "b"),
            ("k", "b", 2, 2, "b"),
            ("l", "a", 0, 2, "b"),
            ("l", "b", 2, 2, "b"),
            ("m", "a", 1, 1, "a"),
            ("m", "b", 0, 1, "a"),
            ("n", "a", 1, 1, "a"),
            ("n", "b", 0, 1, "a"),
            ("o", "a", 0, 2, "b"),
            ("o", "b", 2, 2, "b"),
        ]
    );
}

/// ADR-021 `--worst-profile` at record groups: the worst profile of a struct is its own greatest
/// value, never that of another struct of the same file. In `s.h`, `A` has 5 members in profile
/// a and 2 in b, `B` has 2 in a and 7 in b, so the worst profile of `A` is a and that of `B` is b.
#[test]
fn the_worst_profile_of_a_record_is_its_own() {
    let record = |ordinal: u32, name: &str, counts: [i64; 2]| {
        let id = format!("[\"s.h\",{ordinal},1]");
        let values = ["a", "b"]
            .into_iter()
            .zip(counts)
            .map(|(profile, n)| {
                let mut count = value("TYPE_MEMBER_COUNT", Scope::E, EntityKind::Record, &id, n);
                count.build_profile_id = Some(profile.into());
                count
            })
            .collect();
        RecordSnapshot {
            id,
            name: Some(name.into()),
            aliases: Some(Vec::new()),
            kind: RecordKind::Struct,
            source_range: SourceRange {
                start: [ordinal, 1],
                end: [ordinal, 20],
            },
            values,
            clang_record_layout: Vec::new(),
        }
    };
    let mut snapshot = snapshot([known(1), known(1)]);
    let mut file = snapshot_file("s.h");
    file.records = vec![record(1, "A", [5, 2]), record(2, "B", [2, 7])];
    snapshot.files = vec![file];
    let rows = aggregate(
        &snapshot,
        &Request {
            level: GroupLevel::Record,
            metrics: vec!["TYPE_MEMBER_COUNT".into()],
            stats: vec![Stat::Max],
            worst_profile: true,
            modules: None,
        },
    )
    .unwrap();
    let short: Vec<_> = rows
        .iter()
        .map(|row| {
            let worst = &row.worst_profile.as_ref().unwrap()[0];
            (
                row.group.record.as_ref().unwrap().name.as_deref().unwrap(),
                row.group.build_profile_id.as_deref().unwrap(),
                stat(row, "max").unwrap(),
                worst.value.as_ref().and_then(|n| n.as_i64()).unwrap(),
                worst.build_profile_id.as_deref().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        short,
        [
            ("A", "a", 5, 5, "a"),
            ("A", "b", 2, 5, "a"),
            ("B", "a", 2, 7, "b"),
            ("B", "b", 7, 7, "b"),
        ]
    );
}

fn at(level: GroupLevel, metric: &str) -> Request {
    Request {
        level,
        metrics: vec![metric.into()],
        stats: vec![Stat::Sum, Stat::Min, Stat::Max, Stat::Mean],
        worst_profile: false,
        modules: None,
    }
}

/// 契約: ADR-094。まとめ方のない区分の指標は、値を持つentityの単位で、保存した値・可用性・
/// 理由をそのまま1行（statは`sum`だけ）に出す。それより粗い単位は未対応。
#[test]
fn a_metric_without_a_combination_is_read_at_its_own_entity() {
    // Three functions with E_RANGE 4, E_MAX 9 (values over two profiles, so no
    // build profile) and one whose E_RANGE is unavailable.
    for (metric, scope, n) in [("E_RANGE", Scope::D, 4), ("E_MAX", Scope::E, 9)] {
        let found = value(metric, scope, EntityKind::Function, "f", n);
        let missing = MetricValue {
            value: None,
            availability: Availability::Unknown,
            unavailable_reason: Some(UnavailableReason::InclusionDependent),
            ..found.clone()
        };
        let snapshot = files(metric, scope, &[("x.c", vec![found, missing])]);
        let rows = aggregate(&snapshot, &at(GroupLevel::Function, metric)).unwrap();
        let cells: Vec<_> = rows
            .iter()
            .map(|row| {
                (
                    row.stats.keys().map(String::as_str).collect::<Vec<_>>(),
                    stat(row, "sum"),
                    row.availability,
                    row.unavailable_reason,
                    row.group.build_profile_id.clone(),
                )
            })
            .collect();
        let keys = vec!["entity_count", "sum"];
        assert_eq!(
            cells,
            [
                (keys.clone(), Some(n), Availability::Available, None, None),
                (
                    keys,
                    None,
                    Availability::Unknown,
                    Some(UnavailableReason::InclusionDependent),
                    None
                ),
            ]
        );
        for level in [GroupLevel::File, GroupLevel::Repository] {
            assert!(matches!(
                aggregate(&snapshot, &at(level, metric)),
                Err(Error::Unsupported { .. })
            ));
        }
    }
    // A distinct set of a file: the file's own count, 3; a directory is coarser.
    let mut snapshot = snapshot([known(1), known(1)]);
    snapshot.files = vec![snapshot_file("x.c")];
    snapshot.files[0].values = vec![value(
        "M_UNUSED_COUNT",
        Scope::M,
        EntityKind::File,
        "x.c",
        3,
    )];
    let rows = aggregate(&snapshot, &at(GroupLevel::File, "M_UNUSED_COUNT")).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(stat(&rows[0], "sum"), Some(3));
    assert!(matches!(
        aggregate(&snapshot, &at(GroupLevel::Directory, "M_UNUSED_COUNT")),
        Err(Error::Unsupported { .. })
    ));
}

/// 契約: ADR-094。実装済みのどの指標も、値を持つentityの単位では断られない。
#[test]
fn every_implemented_metric_is_reported_at_its_own_entity() {
    let empty = snapshot([known(1), known(1)]);
    for metric in &catalog().metrics {
        if metric.catalog_status != CatalogStatus::Implemented {
            continue;
        }
        for kind in metric.entity_kinds.iter().flatten() {
            let level = match kind {
                EntityKind::Function => GroupLevel::Function,
                EntityKind::File => GroupLevel::File,
                EntityKind::Macro => GroupLevel::Macro,
                EntityKind::Record => GroupLevel::Record,
                EntityKind::Variable => GroupLevel::Variable,
                // No report level: artifacts are in the snapshot's own list.
                EntityKind::Artifact => continue,
            };
            let request = at(level, &metric.id);
            Aggregator::for_request(&request, &empty.profiles)
                .unwrap_or_else(|err| panic!("{} at {level:?}: {err}", metric.id));
        }
    }
}
