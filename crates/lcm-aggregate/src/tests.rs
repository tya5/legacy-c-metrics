use lcm_core::{
    AnalysisStatus, Availability, EntityKind, FileSnapshot, FunctionOrigin, FunctionSnapshot,
    GroupLevel, MetricValue, ProfileSnapshot, ReportRow, Scope, Snapshot, SourceRange, ToolInfo,
    UnavailableReason,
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
        })
        .collect();
    Snapshot {
        snapshot_schema_version: Snapshot::SCHEMA_VERSION,
        tool: ToolInfo {
            lcm_version: "0".into(),
            engine_abi_version: 1,
            clang_version: "18".into(),
        },
        config: None,
        excluded_file_count: 0,
        profiles: ["a", "b"]
            .into_iter()
            .map(|id| ProfileSnapshot {
                build_profile_id: id.into(),
                compile_commands: format!("{id}.json"),
                entry_count: 1,
            })
            .collect(),
        files: vec![FileSnapshot {
            path: "x.c".into(),
            input_hash: "sha256:x".into(),
            analysis_status: AnalysisStatus::Complete,
            profiles: vec![],
            values: vec![],
            functions: vec![FunctionSnapshot {
                id: "f".into(),
                name: Some("f".into()),
                effective_name: None,
                origin: FunctionOrigin::Source,
                source_range: SourceRange {
                    start: [1, 1],
                    end: [2, 1],
                },
                values,
            }],
            macros: vec![],
            includes: vec![],
        }],
    }
}

fn request(metric: &str) -> Request {
    Request {
        level: GroupLevel::Repository,
        metrics: vec![metric.into()],
        stats: vec![Stat::Sum, Stat::Max],
        worst_profile: true,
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
    assert!(matches!(
        refused("PP_DIRECTIVE_DENSITY"),
        Error::Unsupported { .. }
    ));
    assert!(matches!(refused("E_MAX"), Error::Unsupported { .. }));
    assert_eq!(refused("NO_SUCH"), Error::UnknownMetric("NO_SUCH".into()));
}
