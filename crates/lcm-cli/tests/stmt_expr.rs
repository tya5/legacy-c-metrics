//! ADR-019 supplement (Issue #76): GNU statement expressions `({ … })` are
//! evaluated in E. Expected values are hand-derived in
//! `tests/fixtures/c/stmt_expr/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::Path;
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn value(function: &Value, metric: &str) -> String {
    let found = function["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["metric_id"] == metric && v["build_profile_id"] == "p")
        .unwrap_or_else(|| panic!("no {metric}"));
    if found["availability"] == "available" {
        found["value"].to_string()
    } else {
        found["unavailable_reason"].as_str().unwrap().to_owned()
    }
}

/// 契約: 文式の中の複合文は通常の文としてEで評価され、関数のEは`unknown`にならない。
/// 中の制御構造・`?:`・`&&`の点、文、入れ子の深さ（文式を含む文より1つ深い）、
/// マクロの本体から来た点の起源、文式の中で閉じる論理演算子の列。
#[test]
fn statement_expressions_are_evaluated_in_e() {
    let cache_tree = capture_fixture::Fixture::new();
    let project = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/stmt_expr");
    let tree = Fixture::new();
    let database = tree.write(
        "p/compile_commands.json",
        serde_json::to_string(&[json!({
            "directory": project.to_str().unwrap(),
            "file": "exprs.c",
            "arguments": ["clang", "-c", "exprs.c"],
        })])
        .unwrap()
        .as_bytes(),
    );
    let output = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .args(["--root", project.to_str().unwrap()])
        .args(["--compile-commands", &format!("p={}", database.display())])
        .arg(project.join("exprs.c"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    // The scan of the source does not follow statement expressions (ADR-018):
    // the S values are unknown and the run is partial. Only E is under test.

    let metrics = [
        "E_COMPLEXITY",
        "STATEMENT_COUNT",
        "COGNITIVE_COMPLEXITY",
        "NESTING_DEPTH",
        "E_SOURCE",
        "E_MACRO_BODY",
    ];
    let mut rows = Vec::new();
    for file in envelope["result"]["files"].as_array().unwrap() {
        for function in file["functions"].as_array().unwrap() {
            let mut row = vec![function["name"].as_str().unwrap().to_owned()];
            row.extend(metrics.map(|metric| value(function, metric)));
            rows.push(row);
        }
    }
    let expected: Vec<Vec<&str>> = vec![
        // name, E_COMPLEXITY, STATEMENT_COUNT, COGNITIVE, NESTING (ADR-041),
        // E_SOURCE, E_MACRO_BODY
        vec!["inner", "3", "7", "3", "2", "3", "0"],
        vec!["biggest", "2", "3", "0", "0", "1", "1"],
        vec!["clamped", "2", "5", "2", "2", "1", "1"],
        vec!["sequence", "3", "3", "2", "0", "3", "0"],
        vec!["deep", "4", "9", "9", "4", "4", "0"],
        vec!["plain", "1", "1", "0", "0", "1", "0"],
    ];
    assert_eq!(rows, expected);
}
