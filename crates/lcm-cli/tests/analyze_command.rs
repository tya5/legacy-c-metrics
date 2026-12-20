use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::{Value, json};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/c/lines")
}

fn analyze(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .arg("analyze")
        .args(args)
        .current_dir(fixtures())
        .output()
        .unwrap()
}

fn analyze_ok(args: &[&str]) -> Value {
    let output = analyze(args);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn metric(file: &Value, id: &str) -> i64 {
    file["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|value| value["metric_id"] == id)
        .unwrap_or_else(|| panic!("{id} is missing"))["value"]
        .as_i64()
        .unwrap()
}

/// 契約: ADR-004「基本行・関数カウント」の期待値（`tests/fixtures/c/lines/README.md`に手導出を記す）。
/// 入力ハッシュはfixtureのバイト列に対する `shasum -a 256` の値。
#[test]
fn line_metrics_match_hand_derived_values() {
    // (file, input_hash, LOC, BLOC, CLOC, SLOC)
    let cases = [
        (
            "mixed.c",
            "sha256:f3af3aa10b525ee46cb82cc1c30293c35aa1118025afd0e1744f80ef71ab1a65",
            [10, 8, 6, 4],
        ),
        (
            "crlf.c",
            "sha256:d20901bd3112066d7361eb69c97edeb59b69927025f96ca6d991e2c3556d8d5f",
            [4, 3, 1, 2],
        ),
        (
            "splices.c",
            "sha256:16b40cff89a25315378101169065d610bae4bd55bd9ef3c710b52c2800beb1df",
            [4, 3, 0, 2],
        ),
        (
            "empty.c",
            "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            [0, 0, 0, 0],
        ),
    ];
    let names: Vec<&str> = cases.iter().map(|case| case.0).collect();
    let json = analyze_ok(&names);
    let files = json["result"]["files"].as_array().unwrap();
    assert_eq!(files.len(), cases.len());
    for (file, (name, hash, expected)) in files.iter().zip(cases) {
        assert_eq!(file["path"], name);
        assert_eq!(file["input_hash"], hash, "{name}");
        assert_eq!(file["analysis_status"], "complete", "{name}");
        let actual = ["LOC", "BLOC", "CLOC", "SLOC"].map(|id| metric(file, id));
        assert_eq!(actual, expected, "{name}: LOC, BLOC, CLOC, SLOC");
    }
}

/// 契約: FR-036の封筒とbasic-design §6のスナップショット・値レコードの形。
#[test]
fn analyze_prints_envelope_with_snapshot() {
    let json = analyze_ok(&["empty.c"]);
    assert_eq!(json["lcm_output_version"], 1);
    assert_eq!(json["command"], "analyze");
    assert_eq!(json["status"], "complete");
    assert_eq!(json["diagnostics"], json!([]));
    assert!(json["error"].is_null());

    let snapshot = &json["result"];
    assert_eq!(snapshot["snapshot_schema_version"], 1);
    assert_eq!(
        snapshot["tool"],
        json!({
            "lcm_version": env!("CARGO_PKG_VERSION"),
            "engine_abi_version": 1,
            "clang_version": "18.1.8"
        })
    );
    assert_eq!(
        snapshot["files"][0]["values"][0],
        json!({
            "metric_id": "LOC",
            "scope": "S",
            "entity_kind": "file",
            "entity_id": "empty.c",
            "build_profile_id": null,
            "value": 0,
            "formula_version": "LOC/v1",
            "availability": "available",
            "unavailable_reason": null
        })
    );
}

/// 契約: FR-011。`lcm analyze` がsource-onlyで出すmetric IDの集合は、カタログのimplementedの集合と一致する。
#[test]
fn emitted_metrics_equal_the_implemented_catalog_set() {
    let file_path = fixtures().join("../functions/ordinary.c");
    let root = fixtures().join("..");
    let json = analyze_ok(&[
        "--root",
        root.to_str().unwrap(),
        file_path.to_str().unwrap(),
    ]);
    let file = &json["result"]["files"][0];
    let ids = |values: &Value| -> BTreeSet<String> {
        values
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value["metric_id"].as_str().unwrap().to_owned())
            .collect()
    };
    let file_ids = ids(&file["values"]);
    let expected_file = [
        "LOC",
        "BLOC",
        "CLOC",
        "SLOC",
        "PP_BRANCH_COUNT",
        "PP_ELIF_COUNT",
        "PP_DEPTH",
        "P_COMPLEXITY",
    ]
    .map(str::to_owned)
    .into();
    assert_eq!(file_ids, expected_file);
    let functions = file["functions"].as_array().unwrap();
    assert!(!functions.is_empty());
    let mut emitted = file_ids;
    for function in functions {
        let function_ids = ids(&function["values"]);
        assert_eq!(function_ids, ["FUNCTION_LOC".to_owned()].into());
        emitted.extend(function_ids);
    }
    let implemented: BTreeSet<String> = lcm_core::catalog()
        .metrics
        .iter()
        .filter(|metric| metric.catalog_status == lcm_core::CatalogStatus::Implemented)
        .map(|metric| metric.id.clone())
        .collect();
    assert_eq!(emitted, implemented);
}

/// 契約: docs/agent-integration.md §2.3。存在しないファイル、ルート外のファイル、
/// ファイル未指定は入力・使用法エラー（終了コード10）。
#[test]
fn bad_inputs_exit_with_10() {
    let outside = format!("{}/../../README.md", fixtures().display());
    let cases: [&[&str]; 3] = [&["no-such-file.c"], &[outside.as_str()], &[]];
    for args in cases {
        assert_eq!(analyze(args).status.code(), Some(10), "{args:?}");
    }
}
