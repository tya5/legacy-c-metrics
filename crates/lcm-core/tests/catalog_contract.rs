use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

use lcm_core::{MetricInputs, catalog};
use serde::Serialize;

fn repo_file(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
}

fn json_name<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value).unwrap() {
        serde_json::Value::String(name) => name,
        other => panic!("expected a string, got {other}"),
    }
}

/// 契約: FR-011「安定したメトリクス識別子」。IDが重複すると他のテストの照合が曖昧になる。
#[test]
fn metric_ids_are_unique() {
    let mut seen = HashSet::new();
    for metric in &catalog().metrics {
        assert!(seen.insert(&metric.id), "duplicate id {}", metric.id);
    }
}

/// The「入力」cell of §3-§9 for the inputs.
fn inputs_cell(inputs: &MetricInputs) -> String {
    let names = |list: &[_]| list.iter().map(json_name).collect::<Vec<_>>().join(", ");
    let mut parts = Vec::new();
    if !inputs.required.is_empty() {
        parts.push(names(&inputs.required));
    }
    if !inputs.optional.is_empty() {
        parts.push(format!("任意: {}", names(&inputs.optional)));
    }
    if parts.is_empty() {
        "なし".to_string()
    } else {
        parts.join("; ")
    }
}

/// `docs/metric-catalog.md` の§3-§9の指標表と§11の集約分類表から取り出した行。
struct DocMetric {
    id: String,
    name: String,
    scopes: Vec<String>,
    unit: String,
    /// `file/function/macro`をそのまま。予定の指標は`—`。
    entity_kinds: String,
    /// `required; 任意: optional`、どちらも空なら`なし`。予定の指標は`—`。
    inputs: String,
    phase: String,
    definition: String,
    aggregation_class: String,
}

fn table_cells(line: &str) -> Option<Vec<&str>> {
    let line = line.trim();
    let inner = line.strip_prefix('|')?.strip_suffix('|')?;
    Some(inner.split('|').map(str::trim).collect())
}

fn is_metric_id(cell: &str) -> bool {
    cell != "ID"
        && cell.starts_with(|c: char| c.is_ascii_uppercase())
        && cell
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

fn parse_doc() -> Vec<DocMetric> {
    let doc = fs::read_to_string(repo_file("docs/metric-catalog.md")).unwrap();
    let lines: Vec<&str> = doc.lines().collect();
    let heading = |prefix: &str| {
        lines
            .iter()
            .position(|line| line.starts_with(prefix))
            .unwrap_or_else(|| panic!("heading {prefix} not found"))
    };
    let (first, diagnostics, aggregation) =
        (heading("## 3."), heading("## 10."), heading("## 11."));

    // 集約分類名 -> 対象ID。メトリクス行を持たない `diagnostic` はカタログに含めない。
    let mut class_of = std::collections::HashMap::new();
    for line in &lines[aggregation..] {
        let Some(cells) = table_cells(line) else {
            continue;
        };
        let class = match cells[0] {
            "unique-source additive" => "unique_source_additive",
            "function distribution" => "function_distribution",
            "type distribution" => "type_distribution",
            "variable distribution" => "variable_distribution",
            "macro distribution" => "macro_distribution",
            "defined max/mean" => "defined_max_mean",
            "profile statistic" => "profile_statistic",
            "ratios" => "ratio",
            "graph-derived" => "graph_derived",
            "distinct set" => "distinct_set",
            "extrema" => "extrema",
            "boolean/evidence" => "boolean_evidence",
            "artifact size" => "artifact_size",
            "no group aggregate" => "no_group_aggregate",
            _ => continue,
        };
        for id in cells[1].split(',').map(str::trim) {
            assert!(
                class_of.insert(id.to_string(), class).is_none(),
                "{id} is in more than one aggregation row"
            );
        }
    }

    let mut metrics = Vec::new();
    for line in &lines[first..diagnostics] {
        let Some(cells) = table_cells(line) else {
            continue;
        };
        if !is_metric_id(cells[0]) {
            continue;
        }
        assert_eq!(cells.len(), 8, "unexpected column count in `{line}`");
        let aggregation_class = class_of
            .remove(cells[0])
            .unwrap_or_else(|| panic!("{} has no aggregation row", cells[0]));
        metrics.push(DocMetric {
            id: cells[0].to_string(),
            name: cells[1].to_string(),
            scopes: cells[2].split('/').map(str::to_string).collect(),
            unit: match cells[3] {
                "0-100" => "index_0_100",
                unit => unit,
            }
            .to_string(),
            entity_kinds: cells[4].to_string(),
            inputs: cells[5].to_string(),
            phase: cells[6].to_string(),
            definition: cells[7].to_string(),
            aggregation_class: aggregation_class.to_string(),
        });
    }
    assert!(
        class_of.is_empty(),
        "aggregation rows name IDs absent from §3-§9: {:?}",
        class_of.keys().collect::<Vec<_>>()
    );
    metrics
}

/// 契約: 文書同期（docs/testing.md §5）。catalog.jsonはdocs/metric-catalog.md §3-§9と§11の
/// 表と、ID集合・順序・name/scopes/unit/entity_kinds/
/// inputs/phase/definition/aggregation_classまで一致する。
#[test]
fn catalog_matches_metric_catalog_doc() {
    let doc = parse_doc();
    let data = &catalog().metrics;
    assert_eq!(
        data.iter().map(|m| &m.id).collect::<Vec<_>>(),
        doc.iter().map(|m| &m.id).collect::<Vec<_>>(),
        "ID set or order differs from docs/metric-catalog.md"
    );
    for (data, doc) in data.iter().zip(&doc) {
        let id = &doc.id;
        assert_eq!(data.name, doc.name, "{id}: name");
        assert_eq!(
            data.scopes.iter().map(json_name).collect::<Vec<_>>(),
            doc.scopes,
            "{id}: scopes"
        );
        assert_eq!(json_name(&data.unit), doc.unit, "{id}: unit");
        assert_eq!(
            data.entity_kinds
                .as_ref()
                .map_or("—".to_string(), |kinds| if kinds.is_empty() {
                    "なし".to_string()
                } else {
                    kinds.iter().map(json_name).collect::<Vec<_>>().join("/")
                }),
            doc.entity_kinds,
            "{id}: entity_kinds"
        );
        assert_eq!(
            data.inputs.as_ref().map_or("—".to_string(), inputs_cell),
            doc.inputs,
            "{id}: inputs"
        );
        assert_eq!(json_name(&data.phase), doc.phase, "{id}: phase");
        assert_eq!(data.definition, doc.definition, "{id}: definition");
        assert_eq!(
            json_name(&data.aggregation_class),
            doc.aggregation_class,
            "{id}: aggregation_class"
        );
    }
}

fn expected_formula_version(id: &str) -> String {
    match id {
        "S_COMPLEXITY"
        | "S_MAX"
        | "S_AVERAGE"
        | "S_TOTAL"
        | "E_COMPLEXITY"
        | "E_SOURCE"
        | "E_MACRO_BODY"
        | "E_BUILTIN_OR_GENERATED"
        | "E_UNRESOLVED"
        | "E_MAX"
        | "E_MIN"
        | "E_AVERAGE"
        | "E_RANGE"
        | "D_COMPLEXITY" => "LCM-BC-v1".to_string(),
        "P_COMPLEXITY" => "LCM-PC-v1".to_string(),
        "COGNITIVE_COMPLEXITY" => "LCM-COG-v1".to_string(),
        "MAINTAINABILITY_INDEX" => "MAINTAINABILITY_INDEX_V1".to_string(),
        other => format!("{other}/v1"),
    }
}

/// 契約: metric-catalog §1。formula_versionの命名規則。
#[test]
fn formula_versions() {
    for metric in &catalog().metrics {
        assert_eq!(
            metric.formula_version,
            expected_formula_version(&metric.id),
            "{}",
            metric.id
        );
    }
}

/// 値がentityではなくグループに付く指標（`entity_kinds`は空、ADR-057）。
const GROUP_VALUED: [&str; 1] = ["CIRCULAR_DEPENDENCY_COUNT"];

/// 契約: metric-catalog §1。`entity_kinds`と`inputs`は実装済みの指標だけが持つ
/// （予定の指標は未決）。`entity_kinds`は`file`、`function`、`macro`、`record`、`variable`、`artifact`の順に重複なく並べる。
/// 空にできるのは、値がentityでなくグループに付く指標（ADR-057）だけ。
#[test]
fn entity_kinds_and_inputs_are_declared_for_implemented_metrics_only() {
    use lcm_core::{CatalogStatus, EntityKind};
    let rank = |kind: &EntityKind| match kind {
        EntityKind::File => 0,
        EntityKind::Function => 1,
        EntityKind::Macro => 2,
        EntityKind::Record => 3,
        EntityKind::Variable => 4,
        EntityKind::Artifact => 5,
    };
    for metric in &catalog().metrics {
        assert_eq!(
            metric.inputs.is_some(),
            metric.catalog_status == CatalogStatus::Implemented,
            "{}: inputs",
            metric.id
        );
        if let Some(inputs) = &metric.inputs {
            for list in [&inputs.required, &inputs.optional] {
                assert!(
                    list.windows(2).all(|w| w[0] < w[1]),
                    "{}: inputs are in the order of the table, without duplicates",
                    metric.id
                );
            }
            assert!(
                inputs.required.iter().all(|i| !inputs.optional.contains(i)),
                "{}: an input is required or optional",
                metric.id
            );
        }
        match (&metric.catalog_status, &metric.entity_kinds) {
            (CatalogStatus::Implemented, Some(kinds)) => {
                assert_eq!(
                    kinds.is_empty(),
                    GROUP_VALUED.contains(&metric.id.as_str()),
                    "{}: entity_kinds is empty exactly for the metrics valued on a group",
                    metric.id
                );
                assert!(
                    kinds.windows(2).all(|w| rank(&w[0]) < rank(&w[1])),
                    "{}: entity_kinds must be in the order file/function/macro/record",
                    metric.id
                );
            }
            (CatalogStatus::Planned, None) => {}
            (status, kinds) => panic!("{}: {status:?} with entity_kinds {kinds:?}", metric.id),
        }
    }
}
