//! ADR-044: `STATE_MUTATION_COUNT`, `POINTER_DEREFERENCE_COUNT` and
//! `GLOBAL_ACCESS_COUNT` of a function in E, per build profile. Expected values
//! are hand-derived in `tests/fixtures/c/state/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::Path;
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

const METRICS: [&str; 3] = [
    "STATE_MUTATION_COUNT",
    "POINTER_DEREFERENCE_COUNT",
    "GLOBAL_ACCESS_COUNT",
];

/// The function's value of `metric` in profile `p`: the number or the reason.
fn cell(function: &Value, metric: &str) -> String {
    let found: Vec<_> = function["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric)
        .collect();
    let [value] = found.as_slice() else {
        panic!("{metric}: {found:?}");
    };
    assert_eq!(value["scope"], "E", "{metric}");
    assert_eq!(value["build_profile_id"], "p", "{metric}");
    if value["availability"] == "available" {
        value["value"].to_string()
    } else {
        value["unavailable_reason"].as_str().unwrap().to_owned()
    }
}

/// 契約: ADR-044。展開後のASTで評価される式について、代入・複合代入・`++`/`--`の数
/// （初期化子つき宣言は数えない）、単項`*`（関数を指すポインタへのものを除く）・`->`・
/// ポインタ型の値への添字の数（配列への添字は数えない）、ファイルスコープの変数
/// （file static・externを含み、関数内staticを除く）の参照の数。マクロの展開と文式の
/// 中も数え、`sizeof`の中は数えない。可用性と理由は同じ関数の`E_COMPLEXITY`と同じ。
#[test]
fn state_pointer_and_global_counts_in_e() {
    let cache_tree = capture_fixture::Fixture::new();
    let project = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/state");
    let tree = Fixture::new();
    let entries: Vec<Value> = ["s.c", "lost.c"]
        .iter()
        .map(|file| {
            json!({
                "directory": project.to_str().unwrap(),
                "file": file,
                "arguments": ["clang", "-c", file],
            })
        })
        .collect();
    let database = tree.write(
        "p/compile_commands.json",
        serde_json::to_string(&entries).unwrap().as_bytes(),
    );
    let output = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .args(["--root", project.to_str().unwrap()])
        .args(["--compile-commands", &format!("p={}", database.display())])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();

    let mut rows = Vec::new();
    for file in envelope["result"]["files"].as_array().unwrap() {
        for function in file["functions"].as_array().unwrap() {
            let name = function["name"].as_str().unwrap();
            let complexity = cell(function, "E_COMPLEXITY");
            let counts = METRICS.map(|metric| cell(function, metric));
            // Unavailable exactly when E_COMPLEXITY is, for its reason.
            if complexity.parse::<i64>().is_err() {
                assert_eq!(counts, [(); 3].map(|()| complexity.clone()), "{name}");
            }
            rows.push(format!(
                "{} {name} | {}",
                file["path"].as_str().unwrap(),
                counts.join(" | ")
            ));
        }
    }
    // file function | mutations | dereferences | global accesses
    assert_eq!(
        rows,
        [
            "s.c assigns | 4 | 0 | 0",
            "s.c pointers | 6 | 5 | 0",
            "s.c calls | 0 | 1 | 0",
            "s.c globals | 2 | 0 | 4",
            "s.c unevaluated | 0 | 0 | 0",
            "s.c macros | 3 | 3 | 1",
            "lost.c lost | missing_header | missing_header | missing_header",
        ]
    );
}
