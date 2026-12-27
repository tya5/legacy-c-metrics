//! Function-level P metrics through `lcm analyze` (docs/metric-catalog.md §6,
//! ADR-004). The expected values are derived by hand in
//! `tests/fixtures/c/function_p/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/c")
}

const P_METRICS: [&str; 4] = [
    "PP_BRANCH_COUNT",
    "PP_ELIF_COUNT",
    "PP_DEPTH",
    "P_COMPLEXITY",
];

/// Per function: PP_BRANCH_COUNT, PP_ELIF_COUNT, PP_DEPTH, P_COMPLEXITY.
const FUNCTIONS: [(&str, [i64; 4]); 6] = [
    ("mixed", [2, 2, 2, 7]),
    ("plain", [0, 0, 0, 1]),
    ("wrapped", [1, 0, 1, 2]),
    ("inside", [0, 0, 0, 1]),
    ("edge", [0, 0, 0, 1]),
    ("sequential", [2, 0, 1, 4]),
];

/// The file's own P values are unchanged: every directive counts.
const FILE: [i64; 4] = [8, 2, 2, 14];

fn values_of(entity: &Value, scope: &str) -> Vec<(String, i64)> {
    entity["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|value| {
            value["scope"] == scope && P_METRICS.contains(&value["metric_id"].as_str().unwrap())
        })
        .map(|value| {
            // Every P value is available with a number (the directive scan does
            // not depend on the S proof).
            assert_eq!(value["availability"], "available", "{value}");
            assert_eq!(value["unavailable_reason"], Value::Null, "{value}");
            (
                value["metric_id"].as_str().unwrap().to_owned(),
                value["value"].as_i64().unwrap(),
            )
        })
        .collect()
}

/// 契約: docs/metric-catalog.md §6 / ADR-004。関数のP値は、関数の物理範囲内の条件ディレクティブだけで決まる。
#[test]
fn function_p_values_match_the_hand_derivation() {
    let cache_tree = capture_fixture::Fixture::new();
    let output = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .current_dir(fixtures())
        .args([
            "analyze",
            "--cache-dir",
            cache_tree.0.to_str().unwrap(),
            "function_p/directives.c",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    let file = &envelope["result"]["files"][0];
    assert_eq!(file["analysis_status"], "complete");

    let expected = |counts: [i64; 4]| -> Vec<(String, i64)> {
        P_METRICS
            .iter()
            .zip(counts)
            .map(|(id, n)| ((*id).to_owned(), n))
            .collect()
    };
    let mut file_p = values_of(file, "P");
    file_p.sort();
    let mut want_file = expected(FILE);
    want_file.sort();
    assert_eq!(file_p, want_file);

    let functions = file["functions"].as_array().unwrap();
    let names: Vec<_> = functions
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        FUNCTIONS.iter().map(|(name, _)| *name).collect::<Vec<_>>()
    );
    for (function, (name, counts)) in functions.iter().zip(FUNCTIONS) {
        assert_eq!(values_of(function, "P"), expected(counts), "{name}");
        for value in function["values"].as_array().unwrap() {
            assert_eq!(value["entity_kind"], "function");
            assert_eq!(value["entity_id"], function["id"]);
        }
    }
}
